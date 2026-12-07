UV_PY := uv run --python 3.12 --with pytest --with pyyaml --with jsonschema

test: UV_PY += --with pypdf
ifneq ($(filter cvm sp_estadual,$(SOURCE)),)
ingest: UV_PY += --with pypdf
endif

.PHONY: test ingest lint-i18n merge-dry-run citations eval

test:
	$(UV_PY) pytest -v contracts/tests/test_contracts.py
	@set -e; for dir in ingest/core/tests ingest/parsers/federal/tests ingest/parsers/sp_estadual/tests ingest/parsers/sp_municipal/tests ingest/parsers/cvm/tests loader/tests locales/tests prompts/tests ci/tests eval/tests; do \
		if [ -d "$$dir" ]; then \
			echo "==> Running pytest in $$dir"; \
			PYTHONPATH=.. $(UV_PY) pytest -v "$$dir"; \
		fi; \
	done
	$(UV_PY) python contracts/tests/check_sentinels.py
	$(UV_PY) python contracts/tests/check_captures.py
	./contracts/tests/check_test_first.sh

ingest:
	@if [ -f ingest/core/__main__.py ]; then \
		PYTHONPATH=.. $(UV_PY) python -m overlay.ingest.core --source "$(SOURCE)"; \
	else \
		echo "not implemented"; \
		exit 1; \
	fi

lint-i18n:
	@if [ -f ci/lint_i18n.py ]; then \
		PYTHONPATH=.. $(UV_PY) python ci/lint_i18n.py; \
	else \
		echo "not implemented"; \
		exit 1; \
	fi

merge-dry-run:
	@if [ -f ci/merge_dry_run.sh ]; then \
		bash ci/merge_dry_run.sh; \
	else \
		echo "not implemented"; \
		exit 1; \
	fi

citations:
	@if [ -f eval/run_citations.py ]; then \
		PYTHONPATH=.. $(UV_PY) python eval/run_citations.py; \
	else \
		echo "not implemented"; \
		exit 1; \
	fi

eval:
	@if [ -f eval/run_eval.py ]; then \
		PYTHONPATH=.. $(UV_PY) python eval/run_eval.py; \
	else \
		echo "not implemented"; \
		exit 1; \
	fi
