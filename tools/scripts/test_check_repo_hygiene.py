#!/usr/bin/env python3
"""Unit tests for tools/scripts/check_repo_hygiene.py using synthetic fixtures."""

from __future__ import annotations

import re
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

    def test_all_workflow_checkouts_disable_persist_credentials(self) -> None:
        workflows_dir = hygiene.ROOT / ".github" / "workflows"
        self.assertTrue(workflows_dir.is_dir(), ".github/workflows ausente.")
        workflow_files = sorted(
            p for p in workflows_dir.iterdir() if p.is_file() and p.suffix in {".yml", ".yaml"}
        )
        self.assertTrue(workflow_files, "Nenhum workflow encontrado em .github/workflows.")

        uses_re = re.compile(
            r"""^uses:\s*['"]?(actions/checkout(?:@[^\s#'"]+)?)['"]?(?:\s+#.*)?$"""
        )
        sha40_re = re.compile(r"^actions/checkout@[0-9a-f]{40}$")
        inline_persist_false_re = re.compile(
            r"^with:\s*\{[^}]*\bpersist-credentials\s*:\s*false\b[^}]*\}(?:\s+#.*)?$"
        )
        persist_false_re = re.compile(r"^persist-credentials:\s*false(?:\s+#.*)?$")

        total_checkouts = 0
        violations: list[str] = []

        for wf in workflow_files:
            rel = wf.relative_to(hygiene.ROOT).as_posix()
            lines = wf.read_text(encoding="utf-8").splitlines()
            idx = 0
            total = len(lines)
            while idx < total:
                raw = lines[idx]
                stripped = raw.lstrip(" ")
                if not stripped or stripped.startswith("#"):
                    idx += 1
                    continue
                item_match = re.match(r"^(\s*)-\s+(.*)$", raw)
                if not item_match:
                    idx += 1
                    continue

                item_indent = len(item_match.group(1))
                block: list[tuple[int, int, str]] = [
                    (idx + 1, item_indent + 2, item_match.group(2).strip())
                ]
                idx += 1
                while idx < total:
                    nxt = lines[idx]
                    nxt_stripped = nxt.lstrip(" ")
                    if not nxt_stripped or nxt_stripped.startswith("#"):
                        idx += 1
                        continue
                    nxt_indent = len(nxt) - len(nxt_stripped)
                    if nxt_indent <= item_indent:
                        break
                    block.append((idx + 1, nxt_indent, nxt_stripped.strip()))
                    idx += 1

                uses_val: str | None = None
                uses_lineno = block[0][0]
                uses_indent: int | None = None
                for lineno, indent, content in block:
                    m = uses_re.match(content)
                    if m:
                        uses_val = m.group(1)
                        uses_lineno = lineno
                        uses_indent = indent
                        break

                if uses_val is None or uses_indent is None:
                    continue

                total_checkouts += 1
                if not sha40_re.match(uses_val):
                    violations.append(
                        f"{rel}:{uses_lineno} '{uses_val}' deve ser fixado em SHA-40."
                    )

                has_persist_false = False
                in_with = False
                with_indent = -1
                for _lineno, indent, content in block:
                    if in_with:
                        if indent <= with_indent:
                            in_with = False
                        elif persist_false_re.match(content):
                            has_persist_false = True
                            break
                    if not in_with and indent == uses_indent:
                        if inline_persist_false_re.match(content):
                            has_persist_false = True
                            break
                        if re.match(r"^with:\s*(?:#.*)?$", content):
                            in_with = True
                            with_indent = indent

                if not has_persist_false:
                    violations.append(
                        f"{rel}:{uses_lineno} '{uses_val}' ausente 'persist-credentials: false'."
                    )

        self.assertGreater(
            total_checkouts,
            0,
            "Nenhum passo actions/checkout encontrado nos workflows.",
        )
        self.assertEqual(
            violations,
            [],
            msg=(
                f"{len(violations)} passo(s) actions/checkout sem 'persist-credentials: false':\n"
                + "\n".join(violations)
            ),
        )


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
