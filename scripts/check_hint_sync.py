#!/usr/bin/env python3
"""Check that stream's hint files equal resonance-lab's (files, pinned hashes, lab's own pins).

  check_hint_sync.py --stream . --lab lab     compare; exit 0 equal, 1 a mismatch, 2 a file or pin missing
  check_hint_sync.py --relevant               read changed paths on stdin, print true or false

Standard library only; it reads two directories and calls no network.
"""
import argparse
import hashlib
import re
import sys
from pathlib import Path

FILES = ("s4.json", "s4.cases.json")
CONSTANTS = {"s4.json": "HINT_TABLE_SHA256", "s4.cases.json": "HINT_CASES_SHA256"}
STREAM_DATA = "crates/core/data"
LAB_DATA = "configs/hints"
HINTS_RS = "crates/core/src/hints.rs"
LAB_TEST = "tests/test_hint_table.py"
RELEVANT = {
    f"{STREAM_DATA}/s4.json",
    f"{STREAM_DATA}/s4.cases.json",
    HINTS_RS,
    "scripts/check_hint_sync.py",
    ".github/workflows/hint-sync.yml",
}
FIX = ("copy both files and both constants together from lab; "
       "see the doc comment above `the_hint_files_are_the_contracts` in crates/core/src/hints.rs")


class Missing(Exception):
    """A file or a pin that must exist does not (exit 2, never a pass)."""


def sha(data):
    return hashlib.sha256(data).hexdigest()


def read(path):
    try:
        return Path(path).read_bytes()
    except OSError as e:
        raise Missing(f"cannot read {path}: {e.strerror}") from e


def pin(text, name, regex, path):
    m = re.search(regex.format(name=name), text)
    if not m:
        raise Missing(f"{path}: no {name} pin found")
    return m.group(1)


def check(stream_dir, lab_dir):
    """Return the list of problems (empty when equal); raise Missing for an unreadable input."""
    stream_dir, lab_dir = Path(stream_dir), Path(lab_dir)
    rs_text = read(stream_dir / HINTS_RS).decode("utf-8", "replace")
    lab_text = read(lab_dir / LAB_TEST).decode("utf-8", "replace")
    problems = []
    for f in FILES:
        name = CONSTANTS[f]
        stream_bytes = read(stream_dir / STREAM_DATA / f)
        lab_bytes = read(lab_dir / LAB_DATA / f)
        stream_hash, lab_hash = sha(stream_bytes), sha(lab_bytes)
        rs_pin = pin(rs_text, name, r"{name}\s*:\s*&str\s*=\s*\"([0-9a-fA-F]{{64}})\"", HINTS_RS)
        lab_pin = pin(lab_text, name, r"{name}\s*=\s*[\"']([0-9a-fA-F]{{64}})[\"']", LAB_TEST)
        if stream_bytes != lab_bytes:
            problems.append(
                f"{STREAM_DATA}/{f} differs from lab {LAB_DATA}/{f}: stream sha256 {stream_hash}, "
                f"lab sha256 {lab_hash}; {FIX}")
        if rs_pin.lower() != lab_hash:
            problems.append(
                f"{HINTS_RS} {name} is {rs_pin}, but lab's {f} hashes to {lab_hash}; {FIX}")
        if lab_pin.lower() != lab_hash:
            problems.append(
                f"lab disagrees with itself: {LAB_TEST} {name} is {lab_pin}, but lab's {LAB_DATA}/{f} "
                f"hashes to {lab_hash} (lab's fault, not stream's)")
    return problems


def relevant(paths):
    return any(p.strip() in RELEVANT for p in paths)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--stream", default=".")
    ap.add_argument("--lab")
    ap.add_argument("--relevant", action="store_true", help="read changed paths on stdin, print true/false")
    args = ap.parse_args(argv)
    if args.relevant:
        print("true" if relevant(sys.stdin.read().splitlines()) else "false")
        return 0
    if not args.lab:
        ap.error("--lab is required")
    try:
        problems = check(args.stream, args.lab)
    except Missing as e:
        print(f"ERROR: {e}", file=sys.stderr)
        return 2
    if problems:
        for p in problems:
            print(f"MISMATCH: {p}")
        return 1
    for f in FILES:
        print(f"ok: {f} sha256 {sha(read(Path(args.stream) / STREAM_DATA / f))}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
