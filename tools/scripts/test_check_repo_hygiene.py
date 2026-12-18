#!/usr/bin/env python3
"""Unit tests for tools/scripts/check_repo_hygiene.py using synthetic fixtures."""

from __future__ import annotations

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import check_repo_hygiene as hygiene  # noqa: E402


def _init_git_repo(tmp: Path) -> None:
    subprocess.run(["git", "init", "-q"], cwd=tmp, check=True)
    subprocess.run(["git", "config", "user.email", "test@arkhe.local"], cwd=tmp, check=True)
    subprocess.run(["git", "config", "user.name", "Test"], cwd=tmp, check=True)


def _track(tmp: Path, rel: str, content: bytes | str) -> None:
    target = tmp / rel
    target.parent.mkdir(parents=True, exist_ok=True)
    if isinstance(content, bytes):
        target.write_bytes(content)
    else:
        target.write_text(content, encoding="utf-8")
    subprocess.run(["git", "add", rel], cwd=tmp, check=True)


class RepoHygieneTests(unittest.TestCase):
    def test_rejects_synthetic_placeholders_and_truncated_certs(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            _init_git_repo(root)
            _track(root, "data.parquet", b"PAR1\n")
            _track(root, "signature.sig", b"SIG1\n")
            _track(root, "data.jsonl", '{"id":1}\n{"id":2}\n')
            _track(
                root,
                "trust.crt",
                "-----BEGIN CERTIFICATE-----\nMIIDdTCCAl2gAwIBAgILBAAAAAABFUtaw5Qw\n-----END CERTIFICATE-----\n",
            )
            _track(
                root,
                "release.asc",
                "-----BEGIN PGP MESSAGE-----\nVersion: GnuPG v1\n\nowGbwMvMwCG2z/Fz\n-----END PGP MESSAGE-----\n",
            )

            res = hygiene.check_repo(root)
            invalid_files = {rel for rel, _ in res["invalid_artifacts"]}
            self.assertEqual(
                invalid_files,
                {"data.parquet", "signature.sig", "data.jsonl", "trust.crt", "release.asc"},
            )

    def test_accepts_valid_parquet_magic_header_and_footer(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            _init_git_repo(root)
            _track(root, "data.parquet", b"PAR1" + b"\x00" * 16 + b"PAR1")
            self.assertEqual(hygiene.main(["--root", str(root)]), 0)

    def test_rejects_empty_contract_and_constructor_only_abi(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            _init_git_repo(root)
            _track(
                root,
                "bridge/stub/ArkheRoyaltyGateway.sol",
                "// SPDX-License-Identifier: MIT\npragma solidity 0.8.28;\ncontract ArkheRoyaltyGateway { constructor() {} }\n",
            )
            _track(
                root,
                "bridge/stub/ArkheRoyaltyGateway.abi",
                '[{"inputs": [], "stateMutability": "nonpayable", "type": "constructor"}]\n',
            )

            res = hygiene.check_repo(root)
            bad = {rel for rel, _ in res["empty_contracts_abis"]}
            self.assertEqual(
                bad,
                {
                    "bridge/stub/ArkheRoyaltyGateway.sol",
                    "bridge/stub/ArkheRoyaltyGateway.abi",
                },
            )

    def test_accepts_non_empty_solidity_contract(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            _init_git_repo(root)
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
            _track(root, "contracts/Settlement.sol", real_sol)
            self.assertEqual(hygiene.main(["--root", str(root)]), 0)

    def test_rejects_orphaned_cargo_manifest(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            _init_git_repo(root)
            _track(
                root,
                "Cargo.toml",
                '[workspace]\nresolver = "2"\nmembers = ["crates/good"]\n',
            )
            _track(root, "crates/good/Cargo.toml", '[package]\nname = "good"\nversion = "0.1.0"\n')
            _track(
                root, "bridge/orphan/Cargo.toml", '[package]\nname = "orphan"\nversion = "0.1.0"\n'
            )

            res = hygiene.check_repo(root)
            self.assertEqual(res["orphaned_manifests"], ["bridge/orphan/Cargo.toml"])
            self.assertEqual(hygiene.main(["--root", str(root)]), 1)

    def test_rejects_forbidden_arkhe_t0_directory(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            _init_git_repo(root)
            _track(root, "arkhe-t0/README.md", "# ArkheOS T0\n")
            _track(root, "arkhe/report.json", '{"status": "ok"}\n')

            res = hygiene.check_repo(root)
            self.assertEqual(res["dir_offending"], ["arkhe-t0/README.md"])
            self.assertEqual(hygiene.main(["--root", str(root)]), 1)

    def test_real_repository_passes(self) -> None:
        rc = hygiene.main(["--root", str(hygiene.ROOT)])
        self.assertEqual(rc, 0)


if __name__ == "__main__":
    unittest.main()
