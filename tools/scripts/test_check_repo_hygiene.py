#!/usr/bin/env python3
"""Unit tests for tools/scripts/check_repo_hygiene.py using synthetic fixtures."""

from __future__ import annotations

import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path, PurePosixPath
from typing import Any

try:
    import yaml
except ModuleNotFoundError:  # pragma: no cover - fallback when PyYAML is not installed
    yaml = None  # type: ignore[assignment]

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


class WorkflowLockfileContractTests(unittest.TestCase):
    """Contract tests ensuring GitHub Actions workflows use `npm ci` when package-lock.json exists."""

    NPM_INSTALL_RE = re.compile(
        r"(?:^|[;&|(\s])npm\s+(?:--prefix\s+(?P<prefix>[^\s;&|)]+)\s+)?install(?:\s|$|[;&|)])"
    )
    CD_DIR_RE = re.compile(r"(?:^|[;&|(\s])cd\s+(?P<dir>[^\s;&|)]+)")

    @staticmethod
    def _normalize_rel_dir(raw: str | None) -> str:
        if not raw:
            return "."
        cleaned = raw.strip().strip("'\"")
        if not cleaned or cleaned in (".", "./"):
            return "."
        return str(PurePosixPath(cleaned))

    @classmethod
    def _discover_package_lock_dirs(cls, repo_root: Path) -> set[str]:
        dirs: set[str] = set()
        for lockfile in repo_root.rglob("package-lock.json"):
            rel = lockfile.relative_to(repo_root)
            if any(part in {".git", "node_modules", "target", ".venv"} for part in rel.parts):
                continue
            parent = rel.parent.as_posix()
            dirs.add(cls._normalize_rel_dir(parent))
        return dirs

    @staticmethod
    def _iter_workflow_steps_stdlib(text: str) -> list[tuple[str, str, str | None, str]]:
        """Fallback extractor when PyYAML is unavailable: returns (job, step_label, workdir, cmd)."""
        entries: list[tuple[str, str, str | None, str]] = []
        lines = text.splitlines()
        in_jobs = False
        current_job = "<unknown>"
        current_step_name = ""
        current_workdir: str | None = None
        current_uses_workdir: str | None = None
        current_install_cmd: str | None = None
        in_steps = False
        step_indent = -1
        step_idx = 0

        def _flush_reusable() -> None:
            nonlocal current_uses_workdir, current_install_cmd
            if current_install_cmd:
                entries.append(
                    (
                        current_job,
                        "reusable-workflow",
                        current_uses_workdir,
                        current_install_cmd,
                    )
                )
            current_uses_workdir = None
            current_install_cmd = None

        i = 0
        while i < len(lines):
            raw = lines[i]
            stripped = raw.strip()
            if not stripped or stripped.startswith("#"):
                i += 1
                continue
            indent = len(raw) - len(raw.lstrip(" "))
            if indent == 0:
                _flush_reusable()
                in_jobs = stripped == "jobs:"
                in_steps = False
                i += 1
                continue
            if not in_jobs:
                i += 1
                continue
            if indent == 2 and stripped.endswith(":") and not stripped.startswith("-"):
                _flush_reusable()
                current_job = stripped[:-1].strip()
                in_steps = False
                step_idx = 0
                i += 1
                continue
            if indent == 4 and stripped == "steps:":
                in_steps = True
                step_indent = -1
                i += 1
                continue
            if not in_steps:
                if stripped.startswith("working_directory:"):
                    current_uses_workdir = stripped.split(":", 1)[1].strip()
                elif stripped.startswith("install_command:"):
                    current_install_cmd = stripped.split(":", 1)[1].strip()
                i += 1
                continue
            if stripped.startswith("- "):
                if step_indent == -1 or indent <= step_indent:
                    step_indent = indent
                    step_idx += 1
                    current_step_name = f"step #{step_idx}"
                    current_workdir = None
                    rest = stripped[2:].strip()
                    if rest.startswith("name:"):
                        current_step_name = rest.split(":", 1)[1].strip().strip("'\"")
                    elif rest.startswith("working-directory:"):
                        current_workdir = rest.split(":", 1)[1].strip()
                    elif rest.startswith("run:"):
                        cmd = rest.split(":", 1)[1].strip()
                        if cmd in ("|", ">", "|-", ">-"):
                            block: list[str] = []
                            j = i + 1
                            while j < len(lines):
                                next_line = lines[j]
                                if (
                                    next_line.strip()
                                    and (len(next_line) - len(next_line.lstrip(" "))) <= indent
                                ):
                                    break
                                block.append(next_line.strip())
                                j += 1
                            cmd = "\n".join(block)
                            i = j - 1
                        entries.append((current_job, current_step_name, current_workdir, cmd))
                i += 1
                continue
            if stripped.startswith("name:"):
                current_step_name = stripped.split(":", 1)[1].strip().strip("'\"")
            elif stripped.startswith("working-directory:"):
                current_workdir = stripped.split(":", 1)[1].strip()
            elif stripped.startswith("run:"):
                cmd = stripped.split(":", 1)[1].strip()
                if cmd in ("|", ">", "|-", ">-"):
                    block = []
                    j = i + 1
                    while j < len(lines):
                        next_line = lines[j]
                        if (
                            next_line.strip()
                            and (len(next_line) - len(next_line.lstrip(" "))) <= indent
                        ):
                            break
                        block.append(next_line.strip())
                        j += 1
                    cmd = "\n".join(block)
                    i = j - 1
                entries.append((current_job, current_step_name, current_workdir, cmd))
            i += 1
        _flush_reusable()
        return entries

    @classmethod
    def _iter_workflow_steps(cls, workflow_path: Path) -> list[tuple[str, str, str | None, str]]:
        text = workflow_path.read_text(encoding="utf-8")
        if yaml is None:
            return cls._iter_workflow_steps_stdlib(text)

        doc: Any = yaml.safe_load(text) or {}
        if not isinstance(doc, dict):
            return []

        default_workdir: str | None = None
        defaults = doc.get("defaults")
        if isinstance(defaults, dict) and isinstance(defaults.get("run"), dict):
            default_workdir = defaults["run"].get("working-directory")

        entries: list[tuple[str, str, str | None, str]] = []
        jobs = doc.get("jobs") or {}
        if not isinstance(jobs, dict):
            return entries

        for job_id, job_cfg in jobs.items():
            if not isinstance(job_cfg, dict):
                continue
            job_workdir = default_workdir
            job_defaults = job_cfg.get("defaults")
            if isinstance(job_defaults, dict) and isinstance(job_defaults.get("run"), dict):
                job_workdir = job_defaults["run"].get("working-directory") or job_workdir

            reusable_with = job_cfg.get("with")
            if isinstance(reusable_with, dict) and isinstance(
                reusable_with.get("install_command"), str
            ):
                entries.append(
                    (
                        str(job_id),
                        "reusable-workflow",
                        reusable_with.get("working_directory"),
                        reusable_with["install_command"],
                    )
                )

            steps = job_cfg.get("steps") or []
            if not isinstance(steps, list):
                continue
            for idx, step in enumerate(steps, start=1):
                if not isinstance(step, dict):
                    continue
                run_cmd = step.get("run")
                if not isinstance(run_cmd, str):
                    continue
                step_name = str(step.get("name") or f"step #{idx}")
                step_workdir = step.get("working-directory") or job_workdir
                entries.append((str(job_id), step_name, step_workdir, run_cmd))

        return entries

    def test_workflows_use_npm_ci_when_package_lock_exists(self) -> None:
        lockfile_dirs = self._discover_package_lock_dirs(hygiene.ROOT)
        self.assertTrue(
            {"frontend", "arkhe-preflight-verifier"}.issubset(lockfile_dirs),
            f"Esperado package-lock.json em frontend/ e arkhe-preflight-verifier/; encontrado: {sorted(lockfile_dirs)}",
        )

        workflows_dir = hygiene.ROOT / ".github" / "workflows"
        workflow_files = sorted(workflows_dir.glob("*.yml"))
        self.assertTrue(workflow_files, "Nenhum workflow encontrado em .github/workflows/*.yml.")

        violations: list[str] = []
        for workflow_path in workflow_files:
            rel_workflow = workflow_path.relative_to(hygiene.ROOT).as_posix()
            for job_id, step_name, raw_workdir, run_cmd in self._iter_workflow_steps(workflow_path):
                effective_dir = self._normalize_rel_dir(raw_workdir)
                for raw_line in run_cmd.splitlines():
                    line = raw_line.split("#", 1)[0].strip()
                    if not line:
                        continue
                    cd_match = self.CD_DIR_RE.search(line)
                    line_dir = (
                        self._normalize_rel_dir(cd_match.group("dir"))
                        if cd_match
                        else effective_dir
                    )
                    for match in self.NPM_INSTALL_RE.finditer(line):
                        prefix = match.group("prefix")
                        target_dir = self._normalize_rel_dir(prefix) if prefix else line_dir
                        if target_dir in lockfile_dirs:
                            violations.append(
                                f"{rel_workflow} [job={job_id}, step={step_name!r}, dir={target_dir}]: "
                                f"usa 'npm install' em diretório com package-lock.json (use 'npm ci'): {line}"
                            )

        self.assertEqual(
            violations,
            [],
            "Workflows não podem invocar 'npm install' em diretórios com package-lock.json:\n"
            + "\n".join(violations),
        )


if __name__ == "__main__":
    unittest.main()
