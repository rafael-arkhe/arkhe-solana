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

    def test_ast_guard_blocks_unsafe_pickle_calls(self) -> None:
        unsafe_cases = [
            ("pickle_load", "import pickle\npickle.load(open('x.pkl', 'rb'))\n", "pickle.load"),
            ("pickle_loads", "import pickle\npickle.loads(b'data')\n", "pickle.loads"),
            (
                "pickle_alias",
                "import pickle as pkl\npkl.load(open('x.pkl', 'rb'))\n",
                "pickle.load",
            ),
            (
                "from_pickle_import",
                "from pickle import loads as ploads\nploads(b'data')\n",
                "pickle.loads",
            ),
            ("joblib_load", "import joblib\njoblib.load('model.joblib')\n", "joblib.load"),
            (
                "allow_pickle_true",
                "import numpy as np\nnp.load('weights.npy', allow_pickle=True)\n",
                "allow_pickle=True",
            ),
            ("torch_load", "import torch\ntorch.load('model.pt')\n", "torch.load"),
            (
                "torch_load_weights_only",
                "import torch\ntorch.load('model.pt', map_location='cpu', weights_only=True)\n",
                "torch.load",
            ),
        ]
        for case_name, source, expected_rule in unsafe_cases:
            with self.subTest(case=case_name), tempfile.TemporaryDirectory() as td:
                root = Path(td)
                _init_git_repo(root)
                rel = f"src/{case_name}.py"
                _track(root, rel, source)

                res = hygiene.check_repo(root)
                violations = res["unsafe_pickle_calls"]
                self.assertTrue(
                    any(v[0] == rel and v[2] == expected_rule for v in violations),
                    f"expected {expected_rule} violation for {case_name}, got {violations}",
                )
                self.assertEqual(hygiene.main(["--root", str(root)]), 1)

                _track(root, ".github/repo-hygiene-allowlist.txt", f"unsafe-pickle:{rel}\n")
                self.assertEqual(hygiene.main(["--root", str(root)]), 0)

        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            _init_git_repo(root)
            safe_rel = "src/safe_loader.py"
            _track(
                root,
                safe_rel,
                "import json\n"
                "import numpy as np\n"
                "DOC = 'pickle.load and torch.load are forbidden outside allowlist'\n"
                "def load_safe(path: str):\n"
                "    _ = json.loads('{}')\n"
                "    return np.load(path, allow_pickle=False)\n",
            )
            self.assertEqual(hygiene.check_repo(root)["unsafe_pickle_calls"], [])
            self.assertEqual(hygiene.main(["--root", str(root)]), 0)


class MakefileLocalPipelineContractTests(unittest.TestCase):
    """Contract test for the canonical 7-stage local pipeline in root Makefile."""

    REQUIRED_STAGES: tuple[str, ...] = (
        "validate",
        "compile",
        "test",
        "package",
        "verify",
        "install",
    )

    @staticmethod
    def _parse_makefile(makefile_path: Path) -> tuple[set[str], dict[str, tuple[str, list[str]]]]:
        raw_lines = makefile_path.read_text(encoding="utf-8").splitlines()
        logical_lines: list[str] = []
        buf = ""
        for line in raw_lines:
            if line.startswith("\t"):
                if buf:
                    logical_lines.append(buf)
                    buf = ""
                logical_lines.append(line)
                continue
            if line.rstrip().endswith("\\"):
                buf += line.rstrip()[:-1] + " "
            else:
                if buf:
                    logical_lines.append(buf + line)
                    buf = ""
                else:
                    logical_lines.append(line)
        if buf:
            logical_lines.append(buf)

        phony: set[str] = set()
        targets: dict[str, tuple[str, list[str]]] = {}
        current_target: str | None = None

        for line in logical_lines:
            if not line or line.lstrip().startswith("#"):
                continue
            if line.startswith("\t"):
                if current_target is not None:
                    targets[current_target][1].append(line.strip())
                continue
            if line.startswith(".PHONY:"):
                phony.update(line.split(":", 1)[1].split())
                current_target = None
                continue
            if ":" in line and not line.startswith((" ", "\t")):
                lhs, rhs = line.split(":", 1)
                if "=" in lhs:
                    current_target = None
                    continue
                target_name = lhs.strip()
                targets[target_name] = (rhs.strip(), [])
                current_target = target_name
            else:
                current_target = None

        return phony, targets

    def test_makefile_declares_and_wires_seven_stage_local_pipeline(self) -> None:
        makefile_path = hygiene.ROOT / "Makefile"
        self.assertTrue(makefile_path.is_file(), "Makefile raiz ausente.")

        phony, targets = self._parse_makefile(makefile_path)
        expected_targets = (*self.REQUIRED_STAGES, "pipeline-local")

        for name in expected_targets:
            self.assertIn(name, phony, f"Alvo '{name}' ausente em .PHONY do Makefile.")
            self.assertIn(name, targets, f"Alvo '{name}' não definido no Makefile.")

        self.assertEqual(
            targets["pipeline-local"][0].split(),
            list(self.REQUIRED_STAGES),
            "pipeline-local deve orquestrar validate compile test package verify install em ordem.",
        )

        def _combined(target: str) -> str:
            prereqs, recipe = targets[target]
            return "\n".join([prereqs, *recipe])

        for stage in self.REQUIRED_STAGES:
            stage_text = _combined(stage)
            self.assertNotIn(
                "|| true",
                stage_text,
                f"Estágio '{stage}' não pode usar '|| true' (deve ser fail-closed).",
            )

        validate_text = _combined("validate")
        for token in (
            "check_zero_byte_files.py",
            "check_repo_hygiene.py",
            "check_single_workspace.py",
            "check_cargo_workspace_ci_coverage.py",
            "check_pt_br_locale.py",
            "check_docs_i18n_parity.py --mode strict",
            "scripts/check-pt-br-localization.mjs",
            "ruff check .",
            "ruff format --check .",
            "fmt --all --check",
            "clippy --workspace --locked -- -D warnings",
            "run lint",
            "--prefix frontend run lint",
            "--prefix frontend run typecheck",
            "--prefix arkhe-preflight-verifier run lint",
        ):
            self.assertIn(token, validate_text, f"Estágio 'validate' deve incluir '{token}'.")

        compile_text = _combined("compile")
        for token in ("build --locked --workspace", "--prefix frontend run build"):
            self.assertIn(token, compile_text, f"Estágio 'compile' deve incluir '{token}'.")

        test_text = _combined("test")
        for token in (
            "--locked --workspace",
            "programs/arkhe-verify/Cargo.toml",
            "test_check_repo_hygiene.py",
            "--prefix frontend test -- --run",
        ):
            self.assertIn(token, test_text, f"Estágio 'test' deve incluir '{token}'.")

        package_text = _combined("package")
        self.assertIn(
            "build --release --locked -p arkhe-attestation -p arkhe-provenance-mcp",
            package_text,
            "Estágio 'package' deve compilar release travado de arkhe-attestation e arkhe-provenance-mcp.",
        )

        verify_text = _combined("verify")
        for token in (
            "test --locked -p arkhe-attestation",
            "federated_conformance",
            "test --locked -p arkhe-solana-billing",
            "programs/arkhe-verify/Cargo.toml",
            "../arkhe",
        ):
            self.assertIn(token, verify_text, f"Estágio 'verify' deve incluir '{token}'.")

        install_text = _combined("install")
        for token in ("fetch --locked", "Cargo.lock", "yarn.lock", "uv.lock"):
            self.assertIn(token, install_text, f"Estágio 'install' deve incluir '{token}'.")


if __name__ == "__main__":
    unittest.main()
