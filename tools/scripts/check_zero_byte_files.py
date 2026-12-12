#!/usr/bin/env python3
"""Guard against unexempted zero-byte git-tracked files.

Scans all git-tracked regular files in the repository and fails with exit code 1
if any zero-byte file is found outside the explicit allowlist.

Uses only the Python 3 standard library (offline, no external dependencies).

Usage (from repository root):
    python3 tools/scripts/check_zero_byte_files.py
"""

from __future__ import annotations

import argparse
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

# Explicit allowlist of tracked files permitted to remain zero bytes.
# Each entry must be justified by a static or runtime reference.
ALLOWLIST: frozenset[str] = frozenset(
    {
        # Referenced via `styleUrl: './app.css'` in arkhe-preflight-verifier/src/app/app.ts
        "arkhe-preflight-verifier/src/app/app.css",
    }
)


def list_tracked_files(root: Path) -> list[str]:
    """Return sorted repository-relative paths of all git-tracked files."""
    out = subprocess.run(
        ["git", "-C", str(root), "ls-files", "-z"],
        capture_output=True,
        check=True,
    ).stdout
    paths = [p.decode("utf-8") for p in out.split(b"\0") if p]
    return sorted(paths)


def find_zero_byte_files(root: Path, files: list[str]) -> tuple[list[str], list[str]]:
    """Return (offending_paths, allowlisted_paths) among tracked regular files."""
    offending: list[str] = []
    allowlisted: list[str] = []

    for rel in files:
        full = root / rel
        if full.is_symlink() or not full.is_file():
            continue
        try:
            size = full.stat().st_size
        except OSError:
            continue
        if size == 0:
            if rel in ALLOWLIST:
                allowlisted.append(rel)
            else:
                offending.append(rel)

    return offending, allowlisted


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Fail if any unexempted git-tracked zero-byte file exists."
    )
    parser.add_argument(
        "--root",
        type=Path,
        default=ROOT,
        help=f"Repository root directory (default: {ROOT}).",
    )
    args = parser.parse_args()
    root = args.root.resolve()

    files = list_tracked_files(root)
    offending, allowlisted = find_zero_byte_files(root, files)

    if not offending:
        print(
            f"ok: zero-byte guard passed ({len(files)} tracked file(s) scanned; "
            f"{len(allowlisted)} allowlisted zero-byte file(s))."
        )
        return 0

    print(f"zero-byte guard FAILED: found {len(offending)} unexempted zero-byte file(s):")
    for rel in offending:
        print(f"::error file={rel}::Unexempted zero-byte tracked file: {rel}")
        print(f"  - {rel}")

    print(
        "Remove unused placeholder files or add a justified entry to ALLOWLIST in "
        "tools/scripts/check_zero_byte_files.py."
    )
    return 1


if __name__ == "__main__":
    sys.exit(main())
