# ARKHE-SOLANA — Pipeline Local Canônico (estágios 1–6 + pipeline-local; deploy é remoto)

SHELL := /usr/bin/env bash
.SHELLFLAGS := -euo pipefail -c

PYTHON ?= python3
UV ?= uv
CARGO ?= cargo
NPM ?= npm
NODE ?= node
RUFF ?= ruff
YAML_PYTHON := $(shell if $(PYTHON) -c "import yaml" >/dev/null 2>&1; then echo "$(PYTHON)"; elif command -v $(UV) >/dev/null 2>&1; then echo "$(UV) run --no-project --with pyyaml $(PYTHON)"; else echo "$(PYTHON)"; fi)

.PHONY: validate compile test package verify install pipeline-local

# ==========================================================================
# PIPELINE LOCAL CANÔNICO (estágios 1–6 + pipeline-local; deploy é remoto)
# ==========================================================================

validate:
	@echo "Contrato do estágio validate pendente de conexão fail-closed." >&2
	@exit 1

compile:
	@echo "Contrato do estágio compile pendente de conexão fail-closed." >&2
	@exit 1

test:
	@echo "Contrato do estágio test pendente de conexão fail-closed." >&2
	@exit 1

package:
	@echo "Contrato do estágio package pendente de conexão fail-closed." >&2
	@exit 1

verify:
	@echo "Contrato do estágio verify pendente de conexão fail-closed." >&2
	@exit 1

install:
	@echo "Contrato do estágio install pendente de conexão fail-closed." >&2
	@exit 1

pipeline-local: validate compile test package verify install
	@echo "=== Pipeline local Arkhe-Solana (estágios 1–6) concluído com sucesso! ==="
