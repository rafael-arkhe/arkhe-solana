#!/usr/bin/env python3
"""Repository hygiene guard against zero-byte files, fabricated artifacts, empty Solidity stubs,
unlisted Cargo crates, forbidden directories, and placeholder submodules.

Checks all git-tracked files in the repository and fails with exit code 1 if:
1. Any git-tracked regular file has 0 bytes outside the allowlist (``__init__.py`` is allowed).
2. Any git-tracked file lives under a forbidden top-level directory
   (``output/``, ``aegis-main/``, ``vendor/``, ``arkhe-agi-p2p/``) outside the allowlist.
3. ``.gitmodules`` contains a submodule URL pointing to a placeholder domain or owner.
4. Any ``.parquet`` file fails Parquet magic-byte validation (must be >= 12 bytes and start/end with ``PAR1``).
5. Any ``.cer`` or ``.crt`` file fails X.509 PEM/DER structural header validation.
6. Any ``.asc`` file fails OpenPGP ASCII-armor header/body/CRC24 validation.
7. Any ``.sol`` file is an empty or constructor-only stub contract.
8. Any tracked ``Cargo.toml`` defining ``[package]`` is omitted from root ``[workspace].members``
   outside the ``unlisted-crate:`` allowlist.

Uses only the Python 3 standard library (offline, no external dependencies).

Usage (from repository root):
    python3 tools/scripts/check_repo_hygiene.py
"""

from __future__ import annotations

import argparse
import base64
import binascii
import configparser
import re
import subprocess
import sys
from pathlib import Path
from urllib.parse import urlparse

import tomllib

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

PARQUET_MAGIC = b"PAR1"
MIN_PARQUET_SIZE = 12
MIN_DER_CERT_SIZE = 64

PEM_CERT_RE = re.compile(
    r"-----BEGIN CERTIFICATE-----\s*([A-Za-z0-9+/=\s]+?)\s*-----END CERTIFICATE-----",
    re.DOTALL,
)
PGP_ARMOR_RE = re.compile(
    r"-----BEGIN PGP (?P<kind>[A-Z0-9 ]+)-----\r?\n"
    r"(?P<headers>(?:[^\r\n]+:\s*[^\r\n]*\r?\n)*)"
    r"\r?\n"
    r"(?P<body>[A-Za-z0-9+/=\r\n]+?)\r?\n"
    r"=(?P<crc>[A-Za-z0-9+/]{4})\r?\n"
    r"-----END PGP (?P=kind)-----",
    re.DOTALL,
)
SOL_COMMENT_RE = re.compile(r"//[^\n]*|/\*.*?\*/", re.DOTALL)
SOL_CONTRACT_DECL_RE = re.compile(
    r"\b(contract|library|interface|abstract\s+contract)\s+[A-Za-z_]\w*"
)
SOL_NON_CONSTRUCTOR_MEMBER_RE = re.compile(
    r"\b(function\s+[A-Za-z_]\w*|event\s+[A-Za-z_]\w*|error\s+[A-Za-z_]\w*|"
    r"modifier\s+[A-Za-z_]\w*|struct\s+[A-Za-z_]\w*|enum\s+[A-Za-z_]\w*|"
    r"mapping\s*\(|fallback\s*\(|receive\s*\()"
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
    """Load (zero_byte, forbidden_dir, unlisted_crate) allowlists from an optional file."""
    zero_byte: set[str] = set()
    forbidden_dir: set[str] = set()
    unlisted_crate: set[str] = set()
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
        elif line.startswith("unlisted-crate:"):
            unlisted_crate.add(line.removeprefix("unlisted-crate:").strip())
        else:
            zero_byte.add(line)

    return frozenset(zero_byte), frozenset(forbidden_dir), frozenset(unlisted_crate)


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


def _is_valid_der_sequence(data: bytes) -> bool:
    """Validate an ASN.1 DER SEQUENCE header and exact declared length."""
    if len(data) < MIN_DER_CERT_SIZE or data[0] != 0x30:
        return False
    first_len = data[1]
    if first_len < 0x80:
        header_len = 2
        body_len = first_len
    else:
        num_octets = first_len & 0x7F
        if num_octets == 0 or num_octets > 4 or len(data) < 2 + num_octets:
            return False
        header_len = 2 + num_octets
        body_len = int.from_bytes(data[2:header_len], "big")
    return header_len + body_len == len(data)


def validate_parquet_file(path: Path) -> str | None:
    """Return an error string if a .parquet file lacks valid PAR1 header and footer."""
    data = path.read_bytes()
    if (
        len(data) < MIN_PARQUET_SIZE
        or not data.startswith(PARQUET_MAGIC)
        or not data.endswith(PARQUET_MAGIC)
    ):
        return (
            f"invalid Parquet file ({len(data)} bytes): must be >= {MIN_PARQUET_SIZE} bytes "
            f"with PAR1 header and footer"
        )
    return None


def validate_certificate_file(path: Path) -> str | None:
    """Return an error string if a .cer/.crt file is neither a valid PEM nor DER certificate."""
    raw = path.read_bytes()
    if b"-----BEGIN CERTIFICATE-----" in raw:
        try:
            text = raw.decode("ascii")
        except UnicodeDecodeError:
            return "PEM certificate contains non-ASCII bytes"
        match = PEM_CERT_RE.search(text)
        if not match:
            return "PEM certificate missing valid BEGIN/END CERTIFICATE block"
        b64_body = "".join(match.group(1).split())
        try:
            der = base64.b64decode(b64_body, validate=True)
        except binascii.Error:
            return "PEM certificate contains invalid base64 payload"
        if not _is_valid_der_sequence(der):
            return (
                f"PEM certificate payload ({len(der)} bytes) is truncated or not a valid "
                f"ASN.1 DER X.509 SEQUENCE"
            )
        return None

    if not _is_valid_der_sequence(raw):
        return (
            f"DER certificate ({len(raw)} bytes) lacks valid ASN.1 SEQUENCE header "
            f"or declared length does not match file size"
        )
    return None


def validate_pgp_asc_file(path: Path) -> str | None:
    """Return an error string if a .asc file is not valid OpenPGP ASCII armor."""
    try:
        text = path.read_text(encoding="ascii")
    except UnicodeDecodeError:
        return "PGP .asc file contains non-ASCII bytes"

    match = PGP_ARMOR_RE.search(text)
    if not match:
        return "PGP .asc file missing valid BEGIN/END PGP armor headers or CRC24 checksum line"

    b64_body = "".join(match.group("body").split())
    try:
        decoded = base64.b64decode(b64_body, validate=True)
    except binascii.Error:
        return "PGP .asc file contains invalid base64 payload"

    if len(decoded) < 16 or (decoded[0] & 0x80) == 0:
        return "PGP .asc payload is truncated or lacks a valid OpenPGP packet header bit"
    return None


def validate_solidity_file(path: Path) -> str | None:
    """Return an error string if a .sol file is an empty or constructor-only stub."""
    text = path.read_text(encoding="utf-8", errors="replace")
    stripped = SOL_COMMENT_RE.sub("", text)
    if not SOL_CONTRACT_DECL_RE.search(stripped):
        return "Solidity file does not declare a contract, library, or interface"
    if not SOL_NON_CONSTRUCTOR_MEMBER_RE.search(stripped):
        return "Solidity contract is an empty or constructor-only stub with no functional members"
    return None


def find_invalid_artifacts(root: Path, files: list[str]) -> list[tuple[str, str]]:
    """Validate .parquet, .cer, .crt, .asc, and .sol tracked files."""
    violations: list[tuple[str, str]] = []
    for rel in files:
        full = root / rel
        if full.is_symlink() or not full.is_file():
            continue
        suffix = full.suffix.lower()
        err: str | None = None
        if suffix == ".parquet":
            err = validate_parquet_file(full)
        elif suffix in {".cer", ".crt"}:
            err = validate_certificate_file(full)
        elif suffix == ".asc":
            err = validate_pgp_asc_file(full)
        elif suffix == ".sol":
            err = validate_solidity_file(full)
        if err is not None:
            violations.append((rel, err))
    return violations


def find_unlisted_workspace_crates(
    root: Path,
    files: list[str],
    allowlist: frozenset[str] = frozenset(),
) -> list[str]:
    """Return tracked package Cargo.toml files missing from root [workspace].members."""
    root_manifest = root / "Cargo.toml"
    if not root_manifest.is_file():
        return []

    try:
        root_data = tomllib.loads(root_manifest.read_text(encoding="utf-8"))
    except Exception:
        return []

    workspace = root_data.get("workspace")
    if not isinstance(workspace, dict):
        return []

    raw_members = workspace.get("members", [])
    members = {str(m).rstrip("/") for m in raw_members if isinstance(m, str)}

    offending: list[str] = []
    for rel in files:
        if rel == "Cargo.toml" or not rel.endswith("/Cargo.toml"):
            continue
        if rel in allowlist:
            continue
        full = root / rel
        if full.is_symlink() or not full.is_file():
            continue
        try:
            manifest = tomllib.loads(full.read_text(encoding="utf-8"))
        except Exception:
            offending.append(rel)
            continue
        if not isinstance(manifest.get("package"), dict):
            continue
        crate_dir = str(Path(rel).parent.as_posix())
        if crate_dir not in members:
            offending.append(rel)
    return offending


def check_repo(
    root: Path,
    allowlist_file: Path | None = None,
) -> tuple[
    list[str],
    list[str],
    list[tuple[str, str]],
    list[tuple[str, str]],
    list[str],
    int,
    int,
]:
    """Run all hygiene checks and return violations plus scan counts."""
    files = list_tracked_files(root)
    zero_allow, dir_allow, crate_allow = load_allowlist(allowlist_file)
    zero_offending, zero_allowlisted = find_zero_byte_files(root, files, zero_allow)
    dir_offending = find_forbidden_dir_files(files, FORBIDDEN_TOP_LEVEL_DIRS, dir_allow)
    invalid_submodules = find_invalid_gitmodules(root)
    invalid_artifacts = find_invalid_artifacts(root, files)
    unlisted_crates = find_unlisted_workspace_crates(root, files, crate_allow)
    return (
        zero_offending,
        dir_offending,
        invalid_submodules,
        invalid_artifacts,
        unlisted_crates,
        len(files),
        len(zero_allowlisted),
    )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=(
            "Validate repository hygiene (zero-byte files, forbidden dirs, .gitmodules, "
            "binary/certificate/Solidity artifacts, and Cargo workspace membership)."
        )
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

    (
        zero_offending,
        dir_offending,
        invalid_submodules,
        invalid_artifacts,
        unlisted_crates,
        total_files,
        total_allowlisted,
    ) = check_repo(root, allowlist_path)

    if (
        not zero_offending
        and not dir_offending
        and not invalid_submodules
        and not invalid_artifacts
        and not unlisted_crates
    ):
        print(
            f"ok: repo hygiene guard passed ({total_files} tracked file(s) scanned; "
            f"{total_allowlisted} allowlisted zero-byte file(s))."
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
        print(f"repo hygiene FAILED: found {len(invalid_artifacts)} invalid/stub artifact(s):")
        for rel, reason in invalid_artifacts:
            print(f"::error file={rel}::{reason}")
            print(f"  - {rel}: {reason}")

    if unlisted_crates:
        print(
            f"repo hygiene FAILED: found {len(unlisted_crates)} Cargo manifest(s) excluded from "
            f"root [workspace].members:"
        )
        for rel in unlisted_crates:
            print(
                f"::error file={rel}::Package manifest omitted from root Cargo.toml workspace: {rel}"
            )
            print(f"  - {rel}")

    return 1


if __name__ == "__main__":
    sys.exit(main())
