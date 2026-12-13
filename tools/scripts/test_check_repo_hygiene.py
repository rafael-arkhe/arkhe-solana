#!/usr/bin/env python3
"""Unit tests for tools/scripts/check_repo_hygiene.py using synthetic fixtures."""

from __future__ import annotations

import subprocess
import tempfile
import unittest
from pathlib import Path

import check_repo_hygiene as hygiene


def init_git_repo(root: Path) -> None:
    subprocess.run(["git", "init", "-q", str(root)], check=True)
    subprocess.run(["git", "-C", str(root), "config", "user.email", "test@arkhe.dev"], check=True)
    subprocess.run(["git", "-C", str(root), "config", "user.name", "Arkhe Test"], check=True)


def track_file(root: Path, rel: str, content: bytes | str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    if isinstance(content, bytes):
        path.write_bytes(content)
    else:
        path.write_text(content, encoding="utf-8")
    subprocess.run(["git", "-C", str(root), "add", rel], check=True)
    return path


class RepoHygieneTests(unittest.TestCase):
    def test_rejects_5_byte_parquet_placeholder(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            init_git_repo(root)
            track_file(root, "data.parquet", b"PAR1\n")
            self.assertEqual(hygiene.main(["--root", str(root)]), 1)

    def test_accepts_valid_parquet_magic_header_and_footer(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            init_git_repo(root)
            track_file(root, "data.parquet", b"PAR1" + b"\x00" * 16 + b"PAR1")
            self.assertEqual(hygiene.main(["--root", str(root)]), 0)

    def test_rejects_fabricated_certificate_placeholder(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            init_git_repo(root)
            fake_pem = (
                "-----BEGIN CERTIFICATE-----\n"
                "MIIDdTCCAl2gAwIBAgILBAAAAAABFUtaw5QwDQYJKoZIhvcNAQEFBQAwVzELMAkG\n"
                "-----END CERTIFICATE-----\n"
            )
            track_file(root, "trust.crt", fake_pem)
            self.assertEqual(hygiene.main(["--root", str(root)]), 1)

    def test_rejects_fabricated_pgp_asc_placeholder(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            init_git_repo(root)
            fake_asc = (
                "-----BEGIN PGP MESSAGE-----\n"
                "Version: GnuPG v1\n\n"
                "owGbwMvMwCG2z/Fz/4b8w0yMpwlEMSXP\n"
                "-----END PGP MESSAGE-----\n"
            )
            track_file(root, "release.asc", fake_asc)
            self.assertEqual(hygiene.main(["--root", str(root)]), 1)

    def test_rejects_empty_solidity_stub_contract(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            init_git_repo(root)
            stub_sol = (
                "// SPDX-License-Identifier: MIT\n"
                "pragma solidity ^0.8.20;\n"
                "contract ArkheRoyaltyGateway {\n"
                "    constructor() {}\n"
                "}\n"
            )
            track_file(root, "contracts/ArkheRoyaltyGateway.sol", stub_sol)
            self.assertEqual(hygiene.main(["--root", str(root)]), 1)

    def test_accepts_non_empty_solidity_contract(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            init_git_repo(root)
            real_sol = (
                "// SPDX-License-Identifier: MIT\n"
                "pragma solidity ^0.8.20;\n"
                "contract Settlement {\n"
                "    event Settled(bytes32 indexed workId, uint256 amount);\n"
                "    function settle(bytes32 workId) external payable {\n"
                "        emit Settled(workId, msg.value);\n"
                "    }\n"
                "}\n"
            )
            track_file(root, "contracts/Settlement.sol", real_sol)
            self.assertEqual(hygiene.main(["--root", str(root)]), 0)

    def test_rejects_excluded_workspace_crate(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            init_git_repo(root)
            track_file(
                root,
                "Cargo.toml",
                '[workspace]\nresolver = "2"\nmembers = ["crates/included"]\n',
            )
            track_file(
                root,
                "crates/included/Cargo.toml",
                '[package]\nname = "included"\nversion = "0.1.0"\n',
            )
            track_file(
                root,
                "bridge/orphan/Cargo.toml",
                '[package]\nname = "orphan"\nversion = "0.1.0"\n',
            )
            self.assertEqual(hygiene.main(["--root", str(root)]), 1)


if __name__ == "__main__":
    unittest.main()
