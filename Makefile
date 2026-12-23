# ARKHE-SOLANA — Pipeline Local Canônico (estágios 1–6 + pipeline-local; deploy é remoto)

SHELL := /usr/bin/env bash
.SHELLFLAGS := --noprofile --norc -euo pipefail -c

PYTHON ?= python3
UV ?= uv
CARGO ?= cargo
NPM ?= npm
NODE ?= node
YAML_PYTHON := $(shell if $(PYTHON) -c "import yaml" >/dev/null 2>&1; then echo "$(PYTHON)"; elif command -v $(UV) >/dev/null 2>&1; then echo "$(UV) run --no-project --with pyyaml $(PYTHON)"; else echo "$(PYTHON)"; fi)

.PHONY: validate compile test package verify install pipeline-local

# ==========================================================================
# PIPELINE LOCAL CANÔNICO (estágios 1–6 + pipeline-local; deploy é remoto)
# ==========================================================================

validate:
	$(PYTHON) tools/scripts/check_zero_byte_files.py
	$(PYTHON) tools/scripts/check_repo_hygiene.py
	$(PYTHON) tools/scripts/check_single_workspace.py --repo-root .
	$(PYTHON) scripts/check_cargo_workspace_ci_coverage.py --repo-root .
	$(PYTHON) scripts/check_pt_br_locale.py
	$(PYTHON) scripts/check_docs_i18n_parity.py --mode strict
	$(NODE) scripts/check-pt-br-localization.mjs
	ruff check .
	ruff format --check .
	$(CARGO) fmt --all --check
	$(CARGO) clippy --workspace --locked -- -D warnings
	$(NPM) run lint
	$(NPM) --prefix frontend run lint
	$(NPM) --prefix frontend run typecheck
	$(NPM) --prefix arkhe-preflight-verifier run lint

compile:
	$(CARGO) build --locked --workspace
	$(NPM) --prefix frontend run build

test:
	@if $(CARGO) nextest --version >/dev/null 2>&1; then \
		$(CARGO) nextest run --locked --workspace; \
	else \
		$(CARGO) test --locked --workspace; \
	fi
	@if [ -f programs/arkhe-verify/Cargo.lock ]; then \
		$(CARGO) test --locked --manifest-path programs/arkhe-verify/Cargo.toml; \
	else \
		$(CARGO) test --manifest-path programs/arkhe-verify/Cargo.toml; \
	fi
	$(PYTHON) -m unittest tools/scripts/test_check_repo_hygiene.py -v
	$(NPM) --prefix frontend test -- --run

package:
	$(CARGO) build --release --locked -p arkhe-attestation -p arkhe-provenance-mcp

verify:
	$(CARGO) test --locked -p arkhe-attestation
	$(CARGO) test --locked -p arkhe-attestation --test federated_conformance
	$(CARGO) test --locked -p arkhe-solana-billing
	@if [ -f programs/arkhe-verify/Cargo.lock ]; then \
		$(CARGO) test --locked --manifest-path programs/arkhe-verify/Cargo.toml; \
	else \
		$(CARGO) test --manifest-path programs/arkhe-verify/Cargo.toml; \
	fi
	@if [ -d ../arkhe/tools/scripts ]; then \
		echo "=== Executando validadores do hub em ../arkhe ==="; \
		$(PYTHON) ../arkhe/tools/scripts/ptbr_guard.py --repo-root . --glossary ../arkhe/governance/ptbr-glossary.v1.json --baseline .github/ptbr-baseline.json --exclude-paths "docs/en"; \
		$(PYTHON) ../arkhe/tools/scripts/workflow_permissions_guard.py --repo-root .; \
		$(PYTHON) ../arkhe/tools/scripts/ci_supply_chain_guard.py --repo-root .; \
		$(YAML_PYTHON) ../arkhe/tools/scripts/validate_workflows.py --repo-root . --baseline .github/workflow-lint-baseline.json; \
		$(YAML_PYTHON) ../arkhe/tools/scripts/audit_guardrails.py --repo-root .; \
	else \
		echo "Aviso: clone irmão ../arkhe ausente; validadores do hub ignorados nesta execução local."; \
	fi

install:
	$(CARGO) fetch --locked
	@for lockfile in Cargo.lock yarn.lock uv.lock; do \
		if [ ! -s "$$lockfile" ]; then \
			echo "Erro: lockfile obrigatório ausente ou vazio: $$lockfile" >&2; \
			exit 1; \
		fi; \
	done
	@echo "ok: lockfiles verificados (Cargo.lock, yarn.lock, uv.lock)."

pipeline-local: validate compile test package verify install
	@echo "=== Pipeline local Arkhe-Solana (estágios 1–6) concluído com sucesso! ==="
