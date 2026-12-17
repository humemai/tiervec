"""Check that the versions of the Python and Node bindings agree.

    uv run --no-project python -I scripts/check_release_version.py [TAG]

The versions live in five places: rust/Cargo.toml, rust/py/Cargo.toml, rust/node/Cargo.toml, rust/py/pyproject.toml and
rust/node/package.json. With a TAG (the bare version of a release, 0.MINOR.PATCH, no "v") every one of them must be exactly the tag. Without
a TAG (the dry run on a pull request) they must agree on the base number: 0.0.0.dev0 (PEP 440) and 0.0.0-dev.0 (npm) count as 0.0.0.
With a dev TAG (0.MINOR.PATCH.devN, a PyPI-only dev release) rust/py/pyproject.toml must be exactly the tag and the others must have its base number.
Exit 0 if they agree, 1 if not.
"""

import json
import re
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TAG_RE = re.compile(r"0\.[0-9]+\.[0-9]+")
DEV_TAG_RE = re.compile(r"(0\.[0-9]+\.[0-9]+)\.dev[0-9]+")
BASE_RE = re.compile(r"([0-9]+\.[0-9]+\.[0-9]+)(?:\.dev[0-9]+|-dev\.[0-9]+)?")


def versions() -> dict[str, str]:
    found = {}
    for name in ("rust/Cargo.toml", "rust/py/Cargo.toml", "rust/node/Cargo.toml"):
        found[name] = tomllib.loads((ROOT / name).read_text())["package"]["version"]
    found["rust/py/pyproject.toml"] = tomllib.loads((ROOT / "rust/py/pyproject.toml").read_text())["project"]["version"]
    found["rust/node/package.json"] = json.loads((ROOT / "rust/node/package.json").read_text())["version"]
    return found


def main(argv: list[str]) -> int:
    if len(argv) > 2:
        print(__doc__)
        return 1
    found = versions()
    if len(argv) == 2:
        tag = argv[1]
        dev = DEV_TAG_RE.fullmatch(tag)
        if dev:
            wrong = {}
            for name, v in found.items():
                m = BASE_RE.fullmatch(v)
                ok = v == tag if name == "rust/py/pyproject.toml" else (m is not None and m.group(1) == dev.group(1))
                if not ok:
                    wrong[name] = v
            for name, v in found.items():
                print(f"{'FAIL' if name in wrong else 'ok  '} {name}: {v}")
            return 1 if wrong else 0
        if not TAG_RE.fullmatch(tag):
            print(f"error: tag {tag!r} is not 0.MINOR.PATCH (bare version, no v, no suffix)")
            return 1
        wrong = {name: v for name, v in found.items() if v != tag}
    else:
        bases = {}
        for name, v in found.items():
            m = BASE_RE.fullmatch(v)
            bases[name] = m.group(1) if m else v
        want = bases["rust/py/pyproject.toml"]
        wrong = {name: found[name] for name, b in bases.items() if b != want}
    for name, v in found.items():
        print(f"{'FAIL' if name in wrong else 'ok  '} {name}: {v}")
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
