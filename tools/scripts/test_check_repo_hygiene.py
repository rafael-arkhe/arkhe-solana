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


class CiWorkflowConsolidationContractTests(unittest.TestCase):
    """Contract test ensuring i18n-check.yml controls live in ci.yml with npm ci."""

    @staticmethod
    def _parse_workflow_jobs(workflow_path: Path) -> dict[str, list[dict[str, str]]]:
        """Parse GitHub Actions workflow jobs and steps (working-directory + run) using stdlib."""
        lines = workflow_path.read_text(encoding="utf-8").splitlines()
        jobs: dict[str, list[dict[str, str]]] = {}
        in_jobs = False
        current_job: str | None = None
        in_steps = False
        steps_indent = -1
        current_step: dict[str, str] | None = None
        in_run_block = False
        run_key_indent = -1
        run_block_lines: list[str] = []

        def _flush_run_block() -> None:
            nonlocal in_run_block, run_key_indent, run_block_lines
            if in_run_block and current_step is not None:
                current_step["run"] = "\n".join(run_block_lines)
            in_run_block = False
            run_key_indent = -1
            run_block_lines = []

        for raw_line in lines:
            stripped = raw_line.strip()
            indent = len(raw_line) - len(raw_line.lstrip(" "))

            if in_run_block:
                if stripped == "" or indent > run_key_indent:
                    run_block_lines.append(stripped)
                    continue
                _flush_run_block()

            if not stripped or stripped.startswith("#"):
                continue

            if indent == 0:
                in_jobs = stripped == "jobs:"
                current_job = None
                in_steps = False
                current_step = None
                continue

            if not in_jobs:
                continue

            if indent == 2 and stripped.endswith(":") and not stripped.startswith("-"):
                current_job = stripped[:-1].strip()
                jobs[current_job] = []
                in_steps = False
                current_step = None
                continue

            if current_job is None:
                continue

            if indent == 4 and stripped == "steps:":
                in_steps = True
                steps_indent = indent
                current_step = None
                continue

            if in_steps and indent <= steps_indent and not stripped.startswith("-"):
                in_steps = False
                current_step = None
                continue

            if not in_steps:
                continue

            step_item_match = re.match(r"^(\s*)-\s+(.*)$", raw_line)
            if step_item_match and len(step_item_match.group(1)) <= steps_indent + 2:
                current_step = {"working-directory": "", "run": ""}
                jobs[current_job].append(current_step)
                rest = step_item_match.group(2).strip()
                key_indent = len(step_item_match.group(1)) + 2
            else:
                if current_step is None:
                    continue
                rest = stripped
                key_indent = indent

            if rest.startswith("working-directory:"):
                val = rest.split(":", 1)[1].strip().strip("\"'")
                current_step["working-directory"] = val
            elif rest.startswith("run:"):
                val = rest.split(":", 1)[1].strip()
                if val in ("|", "|-", "|+", ">", ">-", ">+"):
                    in_run_block = True
                    run_key_indent = key_indent
                    run_block_lines = []
                else:
                    current_step["run"] = val

        _flush_run_block()
        return jobs

    def test_ci_workflow_consolidates_frontend_offline_policy_and_preflight_verifier(
        self,
    ) -> None:
        i18n_workflow = hygiene.ROOT / ".github" / "workflows" / "i18n-check.yml"
        self.assertFalse(
            i18n_workflow.exists(),
            "O workflow duplicado .github/workflows/i18n-check.yml deve permanecer removido após consolidação em ci.yml.",
        )

        ci_workflow = hygiene.ROOT / ".github" / "workflows" / "ci.yml"
        self.assertTrue(ci_workflow.is_file(), ".github/workflows/ci.yml ausente.")
        jobs = self._parse_workflow_jobs(ci_workflow)

        npm_install_re = re.compile(r"\bnpm\s+(?:install|i)\b")
        npm_ci_re = re.compile(r"\bnpm\s+ci\b")
        offline_policy_re = re.compile(r"\bnpm\s+run\s+check:offline-policy\b")
        npm_build_re = re.compile(r"\bnpm\s+run\s+build\b")
        npm_test_re = re.compile(r"\bnpm\s+test\b")

        frontend_consolidated = False
        preflight_consolidated = False

        for job_name, steps in jobs.items():
            frontend_runs = "\n".join(
                s["run"] for s in steps if s["working-directory"] == "frontend" and s["run"]
            )
            if frontend_runs:
                self.assertIsNone(
                    npm_install_re.search(frontend_runs),
                    f"Job '{job_name}' em ci.yml não pode usar 'npm install' em frontend (use 'npm ci').",
                )
                ci_match = npm_ci_re.search(frontend_runs)
                offline_match = offline_policy_re.search(frontend_runs)
                if ci_match and offline_match and ci_match.start() < offline_match.start():
                    frontend_consolidated = True

            preflight_runs = "\n".join(
                s["run"]
                for s in steps
                if s["working-directory"] == "arkhe-preflight-verifier" and s["run"]
            )
            if preflight_runs:
                self.assertIsNone(
                    npm_install_re.search(preflight_runs),
                    f"Job '{job_name}' em ci.yml não pode usar 'npm install' em arkhe-preflight-verifier (use 'npm ci').",
                )
                ci_match = npm_ci_re.search(preflight_runs)
                build_match = npm_build_re.search(preflight_runs)
                test_match = npm_test_re.search(preflight_runs)
                if (
                    ci_match
                    and build_match
                    and test_match
                    and ci_match.start() < build_match.start()
                    and ci_match.start() < test_match.start()
                ):
                    preflight_consolidated = True

        self.assertTrue(
            frontend_consolidated,
            "ci.yml deve executar 'npm ci' seguido de 'npm run check:offline-policy' em working-directory: frontend.",
        )
        self.assertTrue(
            preflight_consolidated,
            "ci.yml deve executar 'npm ci' seguido de 'npm run build' e 'npm test' em working-directory: arkhe-preflight-verifier.",
        )


if __name__ == "__main__":
    unittest.main()
