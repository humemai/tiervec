#!/usr/bin/env python3
"""The index of results/screen/: one folder for each GitHub Actions run that a file of this repository cites.

From the root of the repository:

    uv run --no-project python results/screen/index.py --fetch   # ask GitHub (gh) about runs that runs.tsv does not have yet
    uv run --no-project python results/screen/index.py           # write index.md from runs.tsv and the result files
    uv run --no-project python results/screen/index.py --check   # fail when a cited run is missing, or index.md is out of date

What a run belongs to, and why a run has no files, is written by hand below. Everything else comes from runs.tsv and the result files.
"""
import json
import re
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
RUNS = HERE / "runs.tsv"
INDEX = HERE / "index.md"
COLUMNS = ("run", "workflow", "commit", "kept_by", "date", "artifacts")
REPO = "humemai/tiervec"

BELONGS = {
    "42411834063": "Run time quoted in `.github/workflows/native-image.yml`",
    "42412345737": "Run time quoted in `.github/workflows/slow-tests.yml`",
    "43133522549": "First runs of the benchmark smoke (BENCHMARKS.md)",
    "43165203453": "A failure described in `VKernFixedOrderTest`",
    "46011877820": "The mapped-rows reader, #156 (BENCHMARKS.md); not a screen",
    "46041361120": "The data of the screen: the first run",
    "46042784692": "The data of the screen: step 1, dimensions",
    "46042789843": "The data of the screen: step 1, dimensions",
    "46042794754": "The data of the screen: step 1, dimensions",
    "46042798887": "The data of the screen: step 1, dimensions",
    "46042803864": "The data of the screen: step 1, dimensions",
    "46045542559": "The data of the screen: step 2, clusters",
    "46045546229": "The data of the screen: step 2, clusters",
    "46045549908": "The data of the screen: step 2, clusters",
    "46047276298": "S1 and S2",
    "46047279946": "S1 and S2",
    "46047284166": "S1 and S2",
    "46047308966": "S3, chunks of 64 slots; not used for the bar",
    "46048690710": "S3, chunks of 1,024 slots",
    "46048694959": "S3, chunks of 64 slots",
    "46123331066": "Why alpha 1.2 failed (S1)",
    "46123693234": "S6, the long churn",
    "46123694997": "S6, the long churn",
    "46123696956": "S6, the long churn",
    "46125658829": "A CI smoke quoted in AGENT-MEMORY-BENCHMARK.md",
    "46125748729": "S4: the fast tests on the commit of its runs",
    "46125751544": "S4",
    "46125754168": "S4",
    "46125756314": "S4",
    "46134859212": "S9",
    "46134861588": "S9",
    "46134863884": "S9",
    "46135128948": "S7 and S8, the filter screen",
    "46135169572": "Segments against one graph (#160)",
    "46135171683": "Segments against one graph (#160)",
    "46135174329": "Segments against one graph (#160)",
    "46204347973": "S10 and S11",
    "46204350868": "S10 and S11",
    "46204353550": "S10 and S11",
    "46205112393": "Why rows lose all ways in: the connectivity trace (#161)",
    "46206014338": "S12",
    "46206016728": "S12",
    "46206019117": "S12",
    "46221561641": "S13, the filter pick screen (#162)",
    "46221536230": "S14, the storage screen (#164)",
    "46221538368": "S14, the storage screen (#164)",
    "46221540515": "S14, the storage screen (#164)",
    "46222058386": "S14, the storage screen at 100,000 rows (#164)",
    "46222060463": "S14, the storage screen at 100,000 rows (#164)",
    "46222062566": "S14, the storage screen at 100,000 rows (#164)",
    "46230569895": "S15, the budget scan screen (#209)",
    "46269155629": "S16, the deleted filter screen (#162)",
    "46287299837": "S19, the filter range screen (#12)",
    "46319515881": "S20 and S21, the 1-bit code screen (#164)",
    "46270094607": "S5 and S17, the graph run (#161)",
    "46270097142": "S5 and S17, the tier run (#161)",
    "46270099703": "S5 and S17, the graph run (#161)",
    "46270102116": "S5 and S17, the tier run (#161)",
    "46270104648": "S5 and S17, the graph run (#161)",
    "46270107054": "S5 and S17, the tier run (#161)",
    "46279017547": "Which operation cuts a lost row off (#161)",
    "46281192590": "S18, filtered queries across clusters over the long churn, judged (#161)",
    "46281245213": "S18, the same on the library with the fix of #220, not judged (#161)",
    "46319046959": "S18, rerun on main before S22 (#161)",
    "46320423442": "S22, the first filtered run; its smoke check stopped it before the screen (#161)",
    "46322903539": "S22, the filtered queries (#161)",
    "46320426251": "S22, the long churn (#161)",
    "46320429151": "S22, the long churn (#161)",
    "46320432031": "S22, the long churn (#161)",
    "46328889160": "S23, the outside slot on real embeddings (#161)",
    "46372427911": "S25, the smoke of the in-place delete (#161)",
    "46379551350": "S25, the in-place delete, calibration and first cells (#161)",
    "46440812026": "S25, the in-place delete, the 10,000-row cells (#161)",
    "46358308296": "S24, the arms of S2, S6, S9, and S17 on real embeddings (#161)",
    "46319308456": "The heap of the task log, #227 (results/227); its peak artifacts are a first try of #13",
    "46323025993": "The build estimate against measured peaks, #13 (results/13)",
    "46360614950": "Compactor merges, the first run on synthetic data, #249 (results/249)",
    "46386826498": "Compactor merges, the second run on the DBpedia pool, #249 (results/249)",
    "46386831465": "Compactor merges, the second run on 1M synthetic rows, #249 (results/249)",
    "46384064542": "S26, the size-threshold screen, p200 and p2000 (#275, results/275)",
    "46464437879": "In-degree of INSERT and REBUILD merges, 1,000,000 generated rows, #283 (results/283)",
    "46464443894": "In-degree of INSERT and REBUILD merges, the DBpedia pool, #283 (results/283)",
    "46404204516": "S26, the size-threshold screen, a10k (#275, results/275)",
    "46472852467": "S27, the seal-insert screen, generated data (#297, results/297)",
    "46472857732": "S27, the seal-insert screen, the real pool (#297, results/297)",
    "46488369045": "S28, the seal-fold screen, generated data and the real pool (#297, results/297)",
    "46491739171": "S29, the smoke of the pruning repair of INSERT merges at 3,000 rows, which decides nothing (#283, results/283)",
    "46491977591": "S29, the pruning repair of INSERT merges, the DBpedia pool (#283, results/283)",
    "46495528488": "S29, the pruning repair of INSERT merges, 1,000,000 generated rows (#283, results/283)",
    "46508587624": "S30, the smoke of the length-keeping repair of INSERT merges at 3,000 rows, which decides nothing (#283, results/283)",
    "46508851532": "S30, the length-keeping repair of INSERT merges, the DBpedia pool (#283, results/283)",
    "46513541772": "S30, the length-keeping repair of INSERT merges, 1,000,000 generated rows (#283, results/283)",
    "46578539373": "S31, the smoke of the patch repair of INSERT merges at 3,000 rows, which decides nothing (#318, results/283)",
    "46578747271": "S31, the patch repair of INSERT merges, the DBpedia pool (#318, results/283)",
    "46581050812": "S31, the patch repair of INSERT merges, 1,000,000 generated rows (#318, results/283)",
    "48272612531": "S32, the first run of the IVF screen, which gave no result: the jobs hit the 6 hour limit, and only the three jobs of the real pool left files (#404, results/404)",
    "48382826954": "S32, the IVF screen, after the skew-trigger fix (#515) and the six-part jobs (#517) (#404, results/404)",
    "50040072228": "S44, the dead-share and hard-tail screen (#636, results/636)",
    "50058834316": "S45, the construction precision screen (#642, results/642)",
    "50069486296": "S45 rerun: dbpedia768 cut to 768, fp16 widening vectorized (#642, results/642)",
    "50084356699": "S46, the Rust form of the construction precision screen, on x86-64 and Arm runners (#642, results/642)",
    "51151428345": "S48, SQ8 codes with and without the mean of the segment subtracted (#779, research/779-sq8-mean)",
    "49288555382": "S34, the fp16 copy for the rerank of the SQ8 codes (#563); run on d617b06, before the review fixes of #567; of those only the joint-miss outcome of bar 2 concerns this arm, and no target of the run was a joint miss",
    "49291650460": "S35, the 4-bit codes with and without the rerank, and after churn (#564)",
    "42391333521": "A CI run of the import branch that the first experiment cites (research/earlier-studies/own-vector-20261107/CHANGELOG.md); not a screen",
    "42391577161": "A CI run of the import branch that the first experiment cites (research/earlier-studies/own-vector-20261107/CHANGELOG.md); not a screen",
    "42423445625": "A run of the read-your-writes probe branch cited by research/earlier-studies/tiervec-measure-20261112; not a screen",
    "42424437602": "A run of the read-your-writes probe branch cited by research/earlier-studies/tiervec-measure-20261112; not a screen",
    "42425287804": "A run of the read-your-writes probe branch cited by research/earlier-studies/tiervec-measure-20261112; not a screen",
}

# artifacts that carry input data between the jobs of a run, or are not a result of the screen: not kept here
INPUT_DATA = {"cm-pool": "the DBpedia pool of compactor-merges.yml, 1.5 GB",
              "size-screen-pool": "the DBpedia pool of the size-threshold screen (screen.yml), 1.5 GB",
              "in-place-pool": "the DBpedia pool of the in-place delete screen S25 (screen.yml), 1.5 GB"}

# runs that uploaded no artifact, so there is no result file to keep. All of them ran on GitHub Actions; none was made locally.
NO_FILES = {
    "42411834063": "no artifact; the time quoted from it is in its job log on GitHub only",
    "42412345737": "no artifact; cited for a cancelled job",
    "43133522549": "no artifact; the figures quoted from it are in its job log on GitHub only",
    "43165203453": "no artifact; cited for a test failure",
    "46125658829": "no artifact; the lines quoted from it are in its job log on GitHub only",
    "46125748729": "no artifact; cited for tests that passed",
    "46320423442": "no artifact; the smoke check failed before the screen started",
    "46372427911": "the smoke of S25, which decides nothing; its lines are in its job log on GitHub only",
    "42391333521": "no artifact; a CI run of the import branch, cited by the first experiment; its lines are in its job log on GitHub only",
    "42391577161": "no artifact; a CI run of the import branch, cited by the first experiment; its lines are in its job log on GitHub only",
    "42423445625": "no artifact; a run of the read-your-writes probe, whose figures are in its job log on GitHub only",
    "42424437602": "no artifact; a run of the read-your-writes probe, whose figures are in its job log on GitHub only",
    "42425287804": "no artifact; a run of the read-your-writes probe, whose figures are in its job log on GitHub only",
}

# commits that neither main nor a pull request holds
PATCHES = {"d1675fcd3cba4e47a8c05cb4e91aa43f92072af6": "ryw-d1675fc.patch", "fa11ee4b32de8cfbfd73d8911ef20f72711bf458": "ryw-fa11ee4.patch",
           "8ff6dd58f35c81f993f1ccc145468abe4766fc40": "ryw-8ff6dd5.patch",
           "570cfcc3e692c22ce1d376dc2217d9e580f933aa": "s3-570cfcc.patch", "bd61d0c85c259cd14c0f6cc083ec78309a45c08e": "s5-bd61d0c.patch",
           "345286c2417f1a564cd546a570368a92bdea765d": "lost-ways-345286c.patch",
           "bd163b6fc0b9744f1eded9da3c71623ec768fcdb": "s18-bd163b6.patch",
           "8c0eee602c9506d3081f1e06bf9423dd7a9c486b": "s18-8c0eee6.patch",
           "a72bf23d950a2f7a517f57fce8abca93453c33ae": "s18-a72bf23.patch",
           "8320a1a03048367ee984f2b2c521c3be83ed0752": "s22-8320a1a.patch",
           "43958f08bf06189cec957f0bd4124cf444e6e913": "s22-43958f0.patch",
           "b41a8604fc61bbc6efd4b952481ec2f2e25ec8c4": "s23-b41a860.patch",
           "9f86d8328dd621a6fd83741836961d8787d4cc62": "s24-9f86d83.patch",
           "ef5bca6f3f673d7029638b5f3ce1fff9407fb972": "heap227-ef5bca6.patch",
           "a4c4a3bd8ca669edfcc5a57e28f34e5bbbe72468": "heap13-a4c4a3b.patch",
           "6424495b4302942488d05fac08271adeb9779d91": "s26-6424495.patch",
           "92ea8a6d7cd4b71f2fb28ea765250156cf99665c": "s25-92ea8a6.patch",
           "7638f0a260bf7c82d59a8530d975ca8691c8e5c9": "s25-7638f0a.patch",
           "7133f85a2fd651dfe904c4e4b1e465c560c51527": "s297-7133f85.patch",
           "d24d2b91527154ca9253c5f3c476981bcc4268e8": "s28-d24d2b9.patch",
           "b8a6eae09d3c9122e0147098b29e85e68b5af4ac": "s29-b8a6eae.patch",
           "c2a2bb7ab1768dde086d294ebce3eb67d1722751": "s30-c2a2bb7.patch",
           "229e9ce32e258e1df2a56c50f3eedf2fd171c460": "s31-229e9ce.patch"}


def cited() -> dict:
    """{run id: files that cite it}, over the text files of the repository outside this folder and the vendored brand."""
    names = subprocess.run(["git", "-C", str(ROOT), "ls-files", "-z", "-co", "--exclude-standard"], check=True, capture_output=True,
                           text=True).stdout.split("\0")
    pattern = re.compile(r"actions/runs/(\d+)|(?<![\w.-])(\d{11})(?!\w|\.\d)")
    found: dict = {}
    for name in names:
        if not name.endswith((".md", ".java", ".py", ".yml", ".yaml", ".sh", ".variants")):
            continue
        if name.startswith(("results/screen/", "docs/brand/")):
            continue
        for match in pattern.finditer((ROOT / name).read_text(encoding="utf-8")):
            found.setdefault(match.group(1) or match.group(2), set()).add(name)
    return found


def load() -> dict:
    if not RUNS.is_file():
        return {}
    lines = RUNS.read_text(encoding="utf-8").splitlines()
    return {row[0]: dict(zip(COLUMNS, row)) for row in (line.split("\t") for line in lines[1:])}


def gh(path: str):
    return json.loads(subprocess.run(["gh", "api", path], check=True, capture_output=True, text=True).stdout)


def fetch() -> None:
    rows = load()
    # a run with a folder counts too, and a line whose commit nothing held is asked about again
    done = {run for run, row in rows.items() if row["kept_by"] != "-" or row["commit"] in PATCHES}
    folders = {p.name for p in HERE.iterdir() if p.is_dir() and p.name.isdigit()}
    for run in sorted((set(cited()) | folders | set(rows)) - done):
        info = gh(f"repos/{REPO}/actions/runs/{run}")
        commit = info["head_sha"]
        if gh(f"repos/{REPO}/compare/main...{commit}")["status"] in ("behind", "identical"):
            kept = "main"
        else:
            pulls = gh(f"repos/{REPO}/commits/{commit}/pulls")
            kept = ",".join(f"#{p['number']}" for p in pulls) or "-"
        artifacts = gh(f"repos/{REPO}/actions/runs/{run}/artifacts?per_page=100")["artifacts"]
        names = ",".join(sorted(a["name"] for a in artifacts)) or "-"
        rows[run] = dict(zip(COLUMNS, (run, info["path"].split("/")[-1], commit, kept, info["created_at"][:10], names)))
    text = "".join("\t".join(rows[run][c] for c in COLUMNS) + "\n" for run in sorted(rows))
    RUNS.write_text("\t".join(COLUMNS) + "\n" + text, encoding="utf-8")


def read_run(row: dict, problems: list) -> dict:
    """Seed, settings, and vector lanes from the result files of a run."""
    seeds, lanes, settings = [], [], []
    for artifact in row["artifacts"].split(","):
        if artifact in INPUT_DATA:
            continue
        folder = HERE / row["run"] / artifact
        files = sorted(folder.glob("result.txt")) or sorted(folder.glob("*/result.txt")) or sorted(folder.glob("*.txt")) or sorted(folder.glob("summary.md"))
        if not files:
            problems.append(f"{row['run']}: no result file in {artifact}/")
            continue
        text = files[0].read_text(encoding="utf-8")
        # an artifact with one folder per size: every size names the commit, so each is checked; seed and settings come from the first
        for size in files[1:] if files[0].parent != folder and files[0].name == "result.txt" else []:
            for commit in re.findall(r"\bcommit=([0-9a-f]{40})", size.read_text(encoding="utf-8")):
                if commit != row["commit"]:
                    problems.append(f"{row['run']}: {size.relative_to(HERE / row['run'])} is of commit {commit}, runs.tsv says {row['commit']}")
        head = [line for line in text.splitlines() if line.startswith(("RUN ", "OPTIONS ", "MAPPEDROWS-ENV "))]
        joined = "\n".join(head)
        for commit in re.findall(r"\bcommit=([0-9a-f]{40})", joined):
            if commit != row["commit"]:
                problems.append(f"{row['run']}: {artifact}/ is of commit {commit}, runs.tsv says {row['commit']}")
        seeds += re.findall(r"\bseed=(\d+)", joined)[:1]
        lanes += re.findall(r"\blanes=(\d+)", joined)[:1]
        options = re.search(r"^OPTIONS \{(.*)\}", joined, re.M)
        if options and "preset=" in options.group(1):
            values = dict(item.split("=", 1) for item in options.group(1).split(", ") if "=" in item)
            keys = ("shapes", "latent", "clusters", "turnover")
            settings.append(" ".join(f"{k}={values[k]}" for k in keys if k in values))
    return {"seed": ", ".join(seeds) or "-", "lanes": ", ".join(lanes) or "-", "settings": "; ".join(settings) or "-"}


def build(problems: list) -> str:
    rows, found = load(), cited()
    for run, files in sorted(found.items()):
        if run not in rows:
            problems.append(f"{run}: cited in {', '.join(sorted(files))} and not in runs.tsv")
    folders = {p.name for p in HERE.iterdir() if p.is_dir() and p.name.isdigit()}
    for run in sorted(folders - set(rows)):
        problems.append(f"{run}: a folder without a line in runs.tsv")
    with_files, without = [], []
    for run in sorted(rows):
        row = rows[run]
        if run not in BELONGS:
            problems.append(f"{run}: index.py does not say what it belongs to")
        belongs = BELONGS.get(run, "?")
        link = f"[{run}](https://github.com/{REPO}/actions/runs/{run})"
        commit = f"`{row['commit'][:10]}`"
        if row["commit"] in PATCHES:
            patch = PATCHES[row["commit"]]
            if not (HERE / patch).is_file():
                problems.append(f"{run}: {patch} is missing")
            kept = f"[patch]({patch})"
        else:
            kept = row["kept_by"]
            if kept == "-":
                problems.append(f"{run}: commit {row['commit']} is held by neither main nor a pull request, and has no patch")
        if row["artifacts"] == "-":
            if run not in NO_FILES:
                problems.append(f"{run}: no artifact, and index.py does not say why")
            if run in folders:
                problems.append(f"{run}: listed without artifact, but has a folder")
            without.append(f"| {link} | {belongs} | `{row['workflow']}` | {commit} | {kept} | {NO_FILES.get(run, '?')} |")
        else:
            if run in NO_FILES:
                problems.append(f"{run}: has artifacts, but is also listed as without files")
            data = read_run(row, problems)
            with_files.append(f"| {link} | {belongs} | [folder]({run}/) | {commit} | {kept} | {row['date']} | {data['seed']} | "
                              f"{data['lanes']} | {data['settings']} |")
    lines = [
        "# Index of the cited runs",
        "",
        "Written by `index.py` from `runs.tsv` and the result files. Do not edit it by hand.",
        "",
        f"## Runs with their result files here ({len(with_files)})",
        "",
        "`Held by` says what keeps the commit on GitHub: `main`, a pull request, or a patch in this folder. A run with several artifacts "
        "lists the seed and the vector lanes of each.",
        "",
        "| Run | Belongs to | Files | Commit | Held by | Date | Seed | Lanes | Settings of the screen |",
        "|---|---|---|---|---|---|---|---|---|",
        *with_files,
        "",
        f"## Runs without result files ({len(without)})",
        "",
        "| Run | Belongs to | Workflow | Commit | Held by | Why there is no file |",
        "|---|---|---|---|---|---|",
        *without,
        "",
    ]
    return "\n".join(lines)


def main() -> int:
    mode = sys.argv[1] if len(sys.argv) > 1 else ""
    if mode == "--fetch":
        fetch()
        return 0
    if mode not in ("", "--check"):
        print(__doc__)
        return 2
    problems: list = []
    text = build(problems)
    if mode == "--check" and (not INDEX.is_file() or INDEX.read_text(encoding="utf-8") != text):
        problems.append("index.md is out of date: run index.py")
    for problem in problems:
        print(problem)
    if problems:
        return 1
    if mode == "":
        INDEX.write_text(text, encoding="utf-8")
    found, rows = cited(), load()
    copied = sum(1 for run in found if rows[run]["artifacts"] != "-")
    print(f"{len(found)} cited runs: {copied} with their files here, {len(found) - copied} listed without; {len(rows)} runs in runs.tsv")
    return 0


if __name__ == "__main__":
    sys.exit(main())
