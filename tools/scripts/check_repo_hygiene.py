#!/usr/bin/env python3
"""Repository hygiene guard against zero-byte files, fabricated placeholders, empty contracts/ABIs,
orphaned Cargo manifests, forbidden directories, and placeholder submodules.

Checks all git-tracked files in the repository and fails with exit code 1 if:
1. Any git-tracked regular file has 0 bytes outside the allowlist (``__init__.py`` is allowed).
2. Any git-tracked file lives under a forbidden top-level directory
   (``output/``, ``aegis-main/``, ``vendor/``, ``arkhe-agi-p2p/``) outside the allowlist.
3. ``.gitmodules`` contains a submodule URL pointing to a placeholder domain or owner.
4. Any tracked binary/data/signature artifact (``.parquet``, ``.sig``, ``.jsonl``) has invalid
   headers or is a synthetic placeholder.
5. Any tracked certificate or PGP armor file (``.cer``, ``.crt``, ``.pem``, ``.asc``) is truncated
   or malformed.
6. Any tracked Solidity contract (``.sol``) is an empty constructor-only shell or any tracked ABI
   (``.abi``) lacks functions and events.
7. Any tracked ``Cargo.toml`` under ``crates/`` or ``bridge/`` is orphaned from the root workspace
   outside the ``orphan-crate:`` allowlist.

Uses only the Python 3 standard library (offline, no external dependencies).

Usage (from repository root):
    python3 tools/scripts/check_repo_hygiene.py
"""

from __future__ import annotations

import argparse
import base64
import binascii
import configparser
import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path
from urllib.parse import urlparse

ROOT = Path(__file__).resolve().parents[2]
DEFAULT_ALLOWLIST_FILE = ".github/repo-hygiene-allowlist.txt"

FORBIDDEN_TOP_LEVEL_DIRS: frozenset[str] = frozenset(
    {
        "output",
        "aegis-main",
        "vendor",
        "arkhe-agi-p2p",
    }
)

PLACEHOLDER_HOSTS: frozenset[str] = frozenset(
    {
        "example",
        "example.com",
        "example.org",
        "example.net",
        "localhost",
    }
)

PLACEHOLDER_OWNERS: frozenset[str] = frozenset({"example"})

_PEM_BLOCK_RE = re.compile(
    r"-----BEGIN ([A-Z0-9 ]+)-----\s*(.*?)\s*-----END \1-----",
    re.DOTALL,
)
_SOLIDITY_CONTRACT_RE = re.compile(
    r"\b(?:abstract\s+)?contract\s+([A-Za-z_][A-Za-z0-9_]*)[^{]*\{(.*)\}",
    re.DOTALL,
)
_SOLIDITY_SUBSTANTIVE_RE = re.compile(
    r"\b(function|event|error|mapping|struct|modifier)\b"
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


def load_allowlist(
    allowlist_path: Path | None,
) -> tuple[frozenset[str], frozenset[str], frozenset[str]]:
    """Load (zero_byte, forbidden_dir, orphan_crate) allowlists from an optional allowlist file."""
    zero_byte: set[str] = set()
    forbidden_dir: set[str] = set()
    orphan_crate: set[str] = set()
    if allowlist_path is None or not allowlist_path.is_file():
        return frozenset(), frozenset(), frozenset()

    for raw_line in allowlist_path.read_text(encoding="utf-8").splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("zero-byte:"):
            zero_byte.add(line.removeprefix("zero-byte:").strip())
        elif line.startswith("forbidden-dir:"):
            forbidden_dir.add(line.removeprefix("forbidden-dir:").strip())
        elif line.startswith("orphan-crate:"):
            orphan_crate.add(line.removeprefix("orphan-crate:").strip())
        else:
            zero_byte.add(line)

    return frozenset(zero_byte), frozenset(forbidden_dir), frozenset(orphan_crate)


def find_zero_byte_files(
    root: Path,
    files: list[str],
    allowlist: frozenset[str] = frozenset(),
) -> tuple[list[str], list[str]]:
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
            if Path(rel).name == "__init__.py" or rel in allowlist:
                allowlisted.append(rel)
            else:
                offending.append(rel)

    return offending, allowlisted


def find_forbidden_dir_files(
    files: list[str],
    forbidden_dirs: frozenset[str] = FORBIDDEN_TOP_LEVEL_DIRS,
    allowlist: frozenset[str] = frozenset(),
) -> list[str]:
    """Return tracked paths located inside forbidden top-level directories."""
    offending: list[str] = []
    for rel in files:
        parts = rel.split("/", 1)
        if len(parts) >= 2 and parts[0] in forbidden_dirs:
            if rel not in allowlist:
                offending.append(rel)
    return offending


def is_placeholder_submodule_url(url: str) -> bool:
    """Return True if a .gitmodules URL points to a placeholder host or owner."""
    cleaned = url.strip()
    if not cleaned:
        return True

    host = ""
    path = ""

    if "://" in cleaned:
        parsed = urlparse(cleaned)
        host = (parsed.hostname or "").lower()
        path = parsed.path.lstrip("/")
    elif ":" in cleaned and "@" in cleaned.split(":", 1)[0]:
        user_host, path = cleaned.split(":", 1)
        host = user_host.split("@", 1)[1].lower()
    else:
        return False

    if host in PLACEHOLDER_HOSTS or host.endswith(".example") or host.endswith(".example.com"):
        return True

    first_segment = path.split("/", 1)[0].lower() if path else ""
    if first_segment in PLACEHOLDER_OWNERS:
        return True

    return False


def find_invalid_gitmodules(root: Path) -> list[tuple[str, str]]:
    """Return list of (section, url) pairs in .gitmodules with placeholder URLs."""
    gitmodules = root / ".gitmodules"
    if not gitmodules.is_file():
        return []

    parser = configparser.ConfigParser(interpolation=None)
    parser.read(gitmodules, encoding="utf-8")

    invalid: list[tuple[str, str]] = []
    for section in parser.sections():
        url = parser.get(section, "url", fallback="").strip()
        if is_placeholder_submodule_url(url):
            invalid.append((section, url))
    return invalid


def _is_valid_der_sequence(der: bytes) -> bool:
    """Verify DER buffer starts with ASN.1 SEQUENCE (0x30) and length matches total size."""
    if len(der) < 4 or der[0] != 0x30:
        return False
    first_len = der[1]
    if first_len < 0x80:
        header_len = 2
        content_len = first_len
    else:
        num_len_bytes = first_len & 0x7F
        if num_len_bytes == 0 or num_len_bytes > 4 or len(der) < 2 + num_len_bytes:
            return False
        header_len = 2 + num_len_bytes
        content_len = int.from_bytes(der[2:header_len], "big")
    return header_len + content_len == len(der)


def find_invalid_artifacts(root: Path, files: list[str]) -> list[tuple[str, str]]:
    """Validate binary headers, synthetic placeholders, PEM certificates, and PGP armor."""
    violations: list[tuple[str, str]] = []

    for rel in files:
        full = root / rel
        if full.is_symlink() or not full.is_file():
            continue
        suffix = full.suffix.lower()

        if suffix == ".parquet":
            data = full.read_bytes()
            if len(data) < 12 or not data.startswith(b"PAR1") or not data.endswith(b"PAR1"):
                violations.append(
                    (
                        rel,
                        f"Invalid Parquet binary header/footer (len={len(data)}; expected PAR1...PAR1 >= 12 bytes)",
                    )
                )

        elif suffix == ".sig":
            data = full.read_bytes()
            if len(data) < 32:
                violations.append(
                    (rel, f"Synthetic or truncated signature file (len={len(data)} < 32 bytes)")
                )

        elif suffix == ".jsonl":
            try:
                text = full.read_text(encoding="utf-8")
            except UnicodeDecodeError as exc:
                violations.append((rel, f"Invalid UTF-8 in JSONL file: {exc}"))
                continue
            lines = [ln for ln in text.splitlines() if ln.strip()]
            if not lines:
                violations.append((rel, "Empty JSONL file"))
                continue
            for idx, ln in enumerate(lines, 1):
                try:
                    json.loads(ln)
                except json.JSONDecodeError as exc:
                    violations.append((rel, f"Invalid JSON on line {idx}: {exc}"))
                    break
            else:
                if "/" not in rel and len(text.encode("utf-8")) <= 32:
                    violations.append((rel, "Synthetic root-level placeholder JSONL file"))

        elif suffix in {".cer", ".crt", ".pem"}:
            try:
                text = full.read_text(encoding="utf-8")
            except UnicodeDecodeError as exc:
                violations.append((rel, f"Invalid UTF-8 in certificate file: {exc}"))
                continue
            match = _PEM_BLOCK_RE.search(text)
            if not match:
                violations.append((rel, "Missing valid PEM BEGIN/END armor block"))
                continue
            b64_body = "".join(match.group(2).split())
            try:
                der = base64.b64decode(b64_body, validate=True)
            except binascii.Error as exc:
                violations.append((rel, f"Invalid base64 in PEM block: {exc}"))
                continue
            if not _is_valid_der_sequence(der):
                violations.append(
                    (rel, f"Truncated or invalid ASN.1 DER structure in PEM certificate (decoded={len(der)} bytes)")
                )

        elif suffix == ".asc":
            try:
                text = full.read_text(encoding="utf-8")
            except UnicodeDecodeError as exc:
                violations.append((rel, f"Invalid UTF-8 in PGP armor file: {exc}"))
                continue
            match = _PEM_BLOCK_RE.search(text)
            if not match or not match.group(1).startswith("PGP "):
                violations.append((rel, "Missing valid BEGIN/END PGP armor block"))
                continue
            body_lines = [ln.strip() for ln in match.group(2).splitlines() if ln.strip()]
            # Drop armor headers (e.g. Version: ...)
            payload_lines = [ln for ln in body_lines if ":" not in ln]
            has_crc = any(ln.startswith("=") and len(ln) == 5 for ln in payload_lines)
            b64_lines = [ln for ln in payload_lines if not ln.startswith("=")]
            try:
                decoded = base64.b64decode("".join(b64_lines), validate=True)
            except binascii.Error as exc:
                violations.append((rel, f"Invalid base64 in PGP armor block: {exc}"))
                continue
            if not has_crc or len(decoded) < 48:
                violations.append(
                    (rel, f"Truncated or synthetic PGP armor file (has_crc={has_crc}, decoded={len(decoded)} bytes)")
                )

    return violations


def find_empty_contracts_and_abis(root: Path, files: list[str]) -> list[tuple[str, str]]:
    """Reject empty Solidity stub contracts and constructor-only/malformed ABI files."""
    violations: list[tuple[str, str]] = []

    for rel in files:
        full = root / rel
        if full.is_symlink() or not full.is_file():
            continue
        suffix = full.suffix.lower()

        if suffix == ".sol":
            try:
                src = full.read_text(encoding="utf-8")
            except UnicodeDecodeError as exc:
                violations.append((rel, f"Invalid UTF-8 in Solidity file: {exc}"))
                continue
            # Strip line & block comments before checking for substantive contract members.
            stripped = re.sub(r"//.*", "", src)
            stripped = re.sub(r"/\*.*?\*/", "", stripped, flags=re.DOTALL)
            if "interface " in stripped or "library " in stripped:
                continue
            match = _SOLIDITY_CONTRACT_RE.search(stripped)
            if not match:
                violations.append((rel, "Solidity file does not declare a contract"))
                continue
            body = match.group(2)
            if not _SOLIDITY_SUBSTANTIVE_RE.search(body):
                violations.append(
                    (rel, f"Empty stub Solidity contract '{match.group(1)}' without functions/events/state")
                )

        elif suffix == ".abi":
            try:
                abi = json.loads(full.read_text(encoding="utf-8"))
            except (UnicodeDecodeError, json.JSONDecodeError) as exc:
                violations.append((rel, f"Malformed JSON ABI file: {exc}"))
                continue
            if not isinstance(abi, list) or not abi:
                violations.append((rel, "ABI must be a non-empty JSON array"))
                continue
            has_func = any(isinstance(e, dict) and e.get("type") == "function" for e in abi)
            has_event = any(isinstance(e, dict) and e.get("type") == "event" for e in abi)
            if not has_func or not has_event:
                violations.append(
                    (rel, "Incomplete ABI: must contain at least one function and one event")
                )

    return violations


def find_orphaned_cargo_manifests(
    root: Path,
    files: list[str],
    orphan_allowlist: frozenset[str] = frozenset(),
) -> list[str]:
    """Return tracked Cargo.toml files under crates/ or bridge/ omitted from root [workspace].members."""
    root_manifest = root / "Cargo.toml"
    if not root_manifest.is_file():
        return []

    data = tomllib.loads(root_manifest.read_text(encoding="utf-8"))
    members = set(data.get("workspace", {}).get("members", []))

    orphans: list[str] = []
    for rel in files:
        if rel == "Cargo.toml" or not rel.endswith("/Cargo.toml"):
            continue
        top = rel.split("/", 1)[0]
        if top not in {"crates", "bridge"}:
            continue
        if rel in orphan_allowlist:
            continue
        crate_dir = rel.removesuffix("/Cargo.toml")
        if crate_dir not in members:
            orphans.append(rel)

    return orphans


def check_repo(
    root: Path,
    allowlist_file: Path | None = None,
) -> dict[str, object]:
    """Run all hygiene checks and return structured violations plus scan counts."""
    files = list_tracked_files(root)
    zero_allow, dir_allow, orphan_allow = load_allowlist(allowlist_file)
    zero_offending, zero_allowlisted = find_zero_byte_files(root, files, zero_allow)
    dir_offending = find_forbidden_dir_files(files, FORBIDDEN_TOP_LEVEL_DIRS, dir_allow)
    invalid_submodules = find_invalid_gitmodules(root)
    invalid_artifacts = find_invalid_artifacts(root, files)
    empty_contracts_abis = find_empty_contracts_and_abis(root, files)
    orphaned_manifests = find_orphaned_cargo_manifests(root, files, orphan_allow)

    return {
        "zero_offending": zero_offending,
        "dir_offending": dir_offending,
        "invalid_submodules": invalid_submodules,
        "invalid_artifacts": invalid_artifacts,
        "empty_contracts_abis": empty_contracts_abis,
        "orphaned_manifests": orphaned_manifests,
        "total_files": len(files),
        "total_allowlisted": len(zero_allowlisted),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Validate repository hygiene (zero-byte files, placeholders, certs, contracts/ABIs, Cargo workspace, .gitmodules)."
    )
    parser.add_argument(
        "--root",
        type=Path,
        default=ROOT,
        help=f"Repository root directory (default: {ROOT}).",
    )
    parser.add_argument(
        "--allowlist",
        type=Path,
        default=None,
        help=f"Optional allowlist file (default: <root>/{DEFAULT_ALLOWLIST_FILE} if present).",
    )
    args = parser.parse_args(argv)
    root = args.root.resolve()
    allowlist_path = args.allowlist.resolve() if args.allowlist else root / DEFAULT_ALLOWLIST_FILE

    result = check_repo(root, allowlist_path)
    zero_offending = result["zero_offending"]
    dir_offending = result["dir_offending"]
    invalid_submodules = result["invalid_submodules"]
    invalid_artifacts = result["invalid_artifacts"]
    empty_contracts_abis = result["empty_contracts_abis"]
    orphaned_manifests = result["orphaned_manifests"]

    has_failures = any(
        [
            zero_offending,
            dir_offending,
            invalid_submodules,
            invalid_artifacts,
            empty_contracts_abis,
            orphaned_manifests,
        ]
    )

    if not has_failures:
        print(
            f"ok: repo hygiene guard passed ({result['total_files']} tracked file(s) scanned; "
            f"{result['total_allowlisted']} allowlisted zero-byte file(s))."
        )
        return 0

    if zero_offending:
        print(f"repo hygiene FAILED: found {len(zero_offending)} unexempted zero-byte file(s):")
        for rel in zero_offending:
            print(f"::error file={rel}::Unexempted zero-byte tracked file: {rel}")
            print(f"  - {rel}")

    if dir_offending:
        print(
            f"repo hygiene FAILED: found {len(dir_offending)} tracked file(s) in forbidden "
            f"directories ({', '.join(sorted(FORBIDDEN_TOP_LEVEL_DIRS))}):"
        )
        for rel in dir_offending[:20]:
            print(f"::error file={rel}::Tracked file in forbidden directory: {rel}")
            print(f"  - {rel}")
        if len(dir_offending) > 20:
            print(f"  ... and {len(dir_offending) - 20} more.")

    if invalid_submodules:
        print(f"repo hygiene FAILED: found {len(invalid_submodules)} invalid .gitmodules URL(s):")
        for section, url in invalid_submodules:
            print(
                f"::error file=.gitmodules::Placeholder or empty submodule URL in "
                f"[{section}]: {url!r}"
            )
            print(f"  - [{section}] url = {url!r}")

    if invalid_artifacts:
        print(f"repo hygiene FAILED: found {len(invalid_artifacts)} invalid/placeholder artifact(s):")
        for rel, reason in invalid_artifacts:
            print(f"::error file={rel}::{reason}")
            print(f"  - {rel}: {reason}")

    if empty_contracts_abis:
        print(f"repo hygiene FAILED: found {len(empty_contracts_abis)} empty/incomplete contract or ABI file(s):")
        for rel, reason in empty_contracts_abis:
            print(f"::error file={rel}::{reason}")
            print(f"  - {rel}: {reason}")

    if orphaned_manifests:
        print(f"repo hygiene FAILED: found {len(orphaned_manifests)} orphaned Cargo manifest(s):")
        for rel in orphaned_manifests:
            print(f"::error file={rel}::Orphaned Cargo.toml not registered in root [workspace].members: {rel}")
            print(f"  - {rel}")

    return 1


if __name__ == "__main__":
    sys.exit(main())
