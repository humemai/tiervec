"""Generate RESULTS.md for the own-vector study directory.

Not hand-written: the page lists studies, the rule ids each one answers (read from
the rule index in PREREGISTRATION.md) and the report files and run logs found under
logs/ by file name. No figure is typed here; every number is in the linked files.

Usage: uv run --no-project python -I results_index.py --study-dir DIR \
        [--prereg DIR/PREREGISTRATION.md] [--out RESULTS.md]
"""
import argparse
import datetime
import re
import sys
from pathlib import Path

DIGEST_REL = '../../research/own-vector-results-digest-20261107.md'
EXTRA_DOCS = [
    ('../../research/own-vector-tier-latency-20261107.md', 'tier latency code reading'),
    ('../../VECTOR-PROGRAM.md', 'vector program plan and requirements R1 to R10'),
]

# (regex on the rule group title, report keys, regexes of run logs under logs/)
DS = r'[a-z0-9]+'
STUDIES = [
    (r'^pre-registered rules', [],
     [r'^%s-(?:flat|graph|jvector|jvector-bq|yardstick|yardstick-ivf)\.out$' % DS]),
    (r'^tier rules', [], [r'^%s-tier\.out$' % DS]),
    (r'^the ladder', [], [r'^ladder-.*\.out$']),
    (r'^scale and resource rules', [], [r'^%s-.*(?:fix2|1m|res).*\.out$' % DS]),
    (r'^tier diagnosis rules', ['tier-diag'], [r'^%s-tier-diag\.out$' % DS]),
    (r'^ivf rules', [], [r'^%s-ivf(?:-fix4)?\.out$' % DS]),
    (r'^tier policy rules', ['tier-policy'], [r'^%s-tier-policy\.out$' % DS]),
    (r'^tier p99 under heavy', ['tier-p99'], [r'^%s-tier-p99\.out$' % DS]),
    (r'^tier layout rules', ['tier-layout'], [r'^%s-tier-layout\.out$' % DS]),
    (r'^tier p99 warm-up', ['tier-p99-warm'], [r'^%s-tier-p99-warm\.out$' % DS]),
    (r'^rust smoke', ['rust-smoke'], [r'^.*rust.*\.out$']),
    (r'^record-id reuse', ['tier-ridreuse', 'rid-reuse'], [r'^.*ridreuse.*\.out$']),
]
TOC_RE = re.compile(r'^\| \[([^\]]+)\]\(#([^)]+)\) \| ([^|]+?) \|')
REPORT_RE = re.compile(r'^(?P<key>.+)-(?P<ds>%s)-report\.md$' % DS)


def compress(ids):
    parsed = [re.match(r'^([A-Za-z-]+?)(\d+)([a-z]?)$', i) for i in ids]
    out, i = [], 0
    while i < len(ids):
        m = parsed[i]
        j = i
        while (m and not m.group(3) and j + 1 < len(ids) and parsed[j + 1]
               and not parsed[j + 1].group(3)
               and parsed[j + 1].group(1) == m.group(1)
               and int(parsed[j + 1].group(2)) == int(parsed[j].group(2)) + 1):
            j += 1
        if j - i >= 2:
            out.append('%s to %s' % (ids[i], ids[j]))
            i = j + 1
        else:
            out.append(ids[i])
            i += 1
    return ', '.join(out)


def read_toc(prereg_path):
    groups = {}
    order = []
    for line in Path(prereg_path).read_text().split('\n'):
        m = TOC_RE.match(line)
        if m:
            rid, group = m.group(1), m.group(3).strip()
            if group not in groups:
                groups[group] = {'ids': [], 'anchor': None}
                order.append(group)
            groups[group]['ids'].append(rid)
    return groups, order


def group_anchor(prereg_path, group):
    lines = Path(prereg_path).read_text().split('\n')
    for i, line in enumerate(lines):
        if line.startswith('## ') and group.lower() in line.lower():
            prev = lines[i - 1] if i else ''
            ids = re.findall(r'<a id="([^"]+)"></a>', prev)
            if ids:
                return ids[-1]
    return None


def render(study_dir, prereg_path, stamp):
    study = Path(study_dir)
    logs = study / 'logs'
    names = sorted(p.name for p in logs.iterdir()) if logs.is_dir() else []
    reports = {n: REPORT_RE.match(n) for n in names if n.endswith('report.md')}
    groups, _order = read_toc(prereg_path)
    used_reports = set()
    rows = []
    heads = []
    for line in Path(prereg_path).read_text().split('\n'):
        if line.startswith('## ') and line[3:].strip() not in ('Rule index', 'Sections'):
            t = re.sub(r'^\d{4}-\d{2}-\d{2} [0-9x:]+ KST: ', '', line[3:].strip()).split(' (')[0].strip()
            heads.append(t)
    for gre, rkeys, lres in STUDIES:
        title = next((g for g in heads if re.search(gre, g.lower())), None)
        if title is None:
            continue
        ids = compress(groups[title]['ids']) if title in groups else 'none (no rule ids)'
        anchor = group_anchor(prereg_path, title)
        link = '[#%s](PREREGISTRATION.md#%s)' % (anchor, anchor) if anchor else 'n/a'
        reps = [n for n, m in reports.items() if m and m.group('key') in rkeys]
        used_reports.update(reps)
        rep_cell = ', '.join('[%s](logs/%s)' % (reports[n].group('ds'), n) for n in reps) or 'none yet'
        outs = [n for n in names if any(re.search(r, n) for r in lres)]
        out_cell = ', '.join('[%s](logs/%s)' % (n, n) for n in outs) or 'none yet'
        rows.append('| %s | %s | %s | %s | %s |' % (title, ids, link, rep_cell, out_cell))
    other = [n for n in reports if n not in used_reports]
    digest_ok = (study / DIGEST_REL).exists()
    out = [
        '# Own-vector experiment: results index',
        '',
        'Generated by `results_index.py` on %s from the file names under `logs/` and the rule index '
        'of PREREGISTRATION.md. Nothing here is typed: every number is in the files linked below. '
        'Findings go to a report or the digest, never into PREREGISTRATION.md. Regenerate with '
        '`uv run --no-project python -I results_index.py --study-dir . --out RESULTS.md`.' % stamp,
        '',
        'Digest of the first 100k pass and its generator: [%s](%s)%s' % (
            DIGEST_REL, DIGEST_REL, '' if digest_ok else ' (file not found from here)'),
        '',
        'Report files in `logs/`: %d. Study (rule group in PREREGISTRATION.md), the rule ids it '
        'answers, and where the numbers are:' % len(reports),
        '',
        '| study | rule ids | rules | report files | run logs |',
        '|---|---|---|---|---|',
    ] + rows + ['']
    if other:
        out += ['Report files not matched to a study above: ' + ', '.join(
            '[%s](logs/%s)' % (n, n) for n in other) + '.', '']
    out += ['Other places that hold numbers:', '']
    for rel, what in EXTRA_DOCS:
        ok = (study / rel).exists()
        out.append('- [%s](%s): %s%s' % (rel, rel, what, '' if ok else ' (not found from here)'))
    out.append('')
    return '\n'.join(out)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--study-dir', required=True)
    ap.add_argument('--prereg', default=None)
    ap.add_argument('--out', default=None)
    a = ap.parse_args()
    prereg = a.prereg or str(Path(a.study_dir) / 'PREREGISTRATION.md')
    stamp = datetime.datetime.now().astimezone().strftime('%Y-%m-%d %H:%M %Z')
    text = render(a.study_dir, prereg, stamp)
    if a.out:
        Path(a.out).write_text(text)
    else:
        sys.stdout.write(text)


if __name__ == '__main__':
    main()
